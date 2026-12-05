use crate::{
    cli::{SIGN_IN_ARGUMENT, TRAY_ARGUMENT},
    win::{MutexOwner, eq_ignore_case, wide},
};
use serde::Serialize;
use std::{
    ffi::{OsStr, OsString},
    io,
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::{Component, Path, PathBuf},
};
use windows::{
    Win32::{
        Foundation::{ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND, WIN32_ERROR},
        Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW},
        System::Registry::{
            HKEY, HKEY_CURRENT_USER, KEY_SET_VALUE, REG_OPTION_NON_VOLATILE, REG_SZ, RRF_NOEXPAND,
            RRF_RT_ANY, RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegGetValueW, RegOpenKeyExW,
            RegSetValueExW,
        },
    },
    core::PCWSTR,
};

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const VALUE_NAME: &str = "CodexProxyLauncher";
const MAX_COMMAND_LENGTH: usize = 260;
const WRITE_MUTEX: &str = r"Local\CodexProxyLauncher.StartupRegistration";

#[derive(Debug, Eq, PartialEq)]
enum Entry {
    MissingValue,
    InvalidCommand,
    Registered(Target),
}

#[derive(Debug, Eq, PartialEq)]
struct Target {
    path: PathBuf,
    tray_only: bool,
    available: bool,
}

#[derive(Clone, Default, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StartupStatus {
    pub enabled: bool,
    pub can_edit: bool,
    pub registered_path: Option<String>,
    pub can_switch: bool,
    pub warning: Option<String>,
}

pub struct Registration {
    key: String,
    executable: PathBuf,
}

impl Registration {
    pub fn for_current_user() -> io::Result<Self> {
        Ok(Self {
            key: RUN_KEY.into(),
            executable: std::env::current_exe()?,
        })
    }

    pub fn status(&self, repair: bool) -> StartupStatus {
        let result = if repair {
            self.with_write_lock(|| self.repair())
        } else {
            Ok(())
        };
        self.status_after(result, "无法读取或修复 Windows 登录启动项。")
    }

    pub fn change(&self, enabled: bool) -> StartupStatus {
        let result = self.with_write_lock(|| self.set_enabled(enabled));
        self.status_after(result, "无法更新 Windows 登录启动项。")
    }

    pub fn switch(&self, expected_path: &Path) -> StartupStatus {
        let result = self.transfer_existing(Some(expected_path));
        self.status_after(result, "无法切换 Windows 登录启动项。")
    }

    pub fn transfer_for_install(&self) -> io::Result<()> {
        self.transfer_existing(None)
    }

    fn transfer_existing(&self, expected_path: Option<&Path>) -> io::Result<()> {
        self.with_write_lock(|| {
            let entry = self.read()?;
            let Entry::Registered(target) = &entry else {
                return if entry == Entry::MissingValue && expected_path.is_none() {
                    Ok(())
                } else {
                    Err(io::Error::other("登录启动项已变化或无法识别。"))
                };
            };
            if self.is_current(&target.path) && target.available {
                return Ok(());
            }
            if expected_path.is_some_and(|path| !same_path(path, &target.path)) {
                return Err(io::Error::other("登录启动项已变化，请核对当前路径后重试。"));
            }
            if !recognized_launcher(target) {
                return Err(io::Error::other(
                    "无法确认原登录启动项属于 Codex Proxy Launcher。",
                ));
            }
            self.write_command(target.tray_only, Some(&entry))
        })
    }

    fn with_write_lock<T>(&self, action: impl FnOnce() -> io::Result<T>) -> io::Result<T> {
        let _lock = MutexOwner::acquire_for(WRITE_MUTEX, 1500)
            .map_err(io::Error::other)?
            .ok_or_else(|| io::Error::other("另一个启动器正在更新登录启动项，请稍后重试。"))?;
        action()
    }

    fn status_after(&self, result: io::Result<()>, prefix: &str) -> StartupStatus {
        let entry = self.read();
        let warning = result
            .err()
            .or_else(|| {
                entry
                    .as_ref()
                    .err()
                    .map(|error| io::Error::other(error.to_string()))
            })
            .map(|error| format!("{prefix}\n{error}"));
        match entry {
            Ok(Entry::Registered(target)) => {
                let is_current = self.is_current(&target.path);
                let can_switch = !is_current && recognized_launcher(&target);
                StartupStatus {
                    enabled: target.available,
                    can_edit: true,
                    registered_path: Some(target.path.to_string_lossy().into_owned()),
                    can_switch,
                    warning: warning.or_else(|| {
                        if !target.available {
                            Some("已登记的启动器文件已不存在。".into())
                        } else if can_switch {
                            Some("登录启动项指向另一位置的启动器。".into())
                        } else if !is_current {
                            Some("无法确认已登记的文件属于 Codex Proxy Launcher。".into())
                        } else {
                            None
                        }
                    }),
                }
            }
            Ok(entry) => StartupStatus {
                can_edit: true,
                warning: warning.or_else(|| {
                    (entry == Entry::InvalidCommand)
                        .then(|| "Windows 登录启动项无效，开启开关可重新登记。".into())
                }),
                ..StartupStatus::default()
            },
            Err(_) => StartupStatus {
                warning,
                ..StartupStatus::default()
            },
        }
    }

    fn is_current(&self, path: &Path) -> bool {
        same_path(&self.executable, path)
    }

    fn repair(&self) -> io::Result<()> {
        let entry = self.read()?;
        if let Entry::Registered(target) = &entry
            && !target.available
            && recognized_launcher(target)
        {
            self.write_command(target.tray_only, Some(&entry))?;
        }
        Ok(())
    }

    fn read(&self) -> io::Result<Entry> {
        let key = wide(&self.key);
        let value = wide(VALUE_NAME);
        let mut bytes = [0u16; MAX_COMMAND_LENGTH + 1];
        let mut length = std::mem::size_of_val(&bytes) as u32;
        let mut kind = Default::default();
        let status = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                PCWSTR(key.as_ptr()),
                PCWSTR(value.as_ptr()),
                RRF_RT_ANY | RRF_NOEXPAND,
                Some(&mut kind),
                Some(bytes.as_mut_ptr().cast()),
                Some(&mut length),
            )
        };
        if missing(status) {
            return Ok(Entry::MissingValue);
        }
        if status == windows::Win32::Foundation::ERROR_MORE_DATA {
            return Ok(Entry::InvalidCommand);
        }
        check(status)?;
        if kind != REG_SZ {
            return Ok(Entry::InvalidCommand);
        }
        let text = &bytes[..(length as usize / 2).min(bytes.len())];
        let text = text.strip_suffix(&[0]).unwrap_or(text);
        let Some((path, tray_only)) = parse_command(text) else {
            return Ok(Entry::InvalidCommand);
        };
        Ok(Entry::Registered(Target {
            available: executable_exists(&path)?,
            path,
            tray_only,
        }))
    }

    fn set_enabled(&self, enabled: bool) -> io::Result<()> {
        if enabled {
            return self.write_command(false, None);
        }
        if let Some(key) = self.open_for_write(false)? {
            let value = wide(VALUE_NAME);
            let status = unsafe { RegDeleteValueW(key.0, PCWSTR(value.as_ptr())) };
            if !missing(status) {
                check(status)?;
            }
        }
        if self.read()? != Entry::MissingValue {
            return Err(io::Error::other("Windows 登录启动项未保存为所选设置。"));
        }
        Ok(())
    }

    fn write_command(&self, tray_only: bool, expected: Option<&Entry>) -> io::Result<()> {
        let command = self.command(tray_only)?;
        let key = self
            .open_for_write(expected.is_none())?
            .ok_or_else(|| io::Error::other("无法打开 Windows 登录启动项。"))?;
        if let Some(expected) = expected
            && &self.read()? != expected
        {
            return Err(io::Error::other("登录启动项已变化，请核对当前路径后重试。"));
        }
        let value = wide(VALUE_NAME);
        let raw: Vec<u8> = command.into_iter().flat_map(u16::to_le_bytes).collect();
        check(unsafe { RegSetValueExW(key.0, PCWSTR(value.as_ptr()), None, REG_SZ, Some(&raw)) })?;
        if !matches!(self.read()?, Entry::Registered(target)
            if target.available && target.tray_only == tray_only && self.is_current(&target.path))
        {
            return Err(io::Error::other("Windows 登录启动项未保存为所选设置。"));
        }
        Ok(())
    }

    fn command(&self, tray_only: bool) -> io::Result<Vec<u16>> {
        if !is_executable_path(&self.executable) {
            return Err(io::Error::other("无法确定启动器的 EXE 路径。"));
        }
        let mut command = vec![b'"' as u16];
        command.extend(self.executable.as_os_str().encode_wide());
        let argument = if tray_only {
            TRAY_ARGUMENT
        } else {
            SIGN_IN_ARGUMENT
        };
        command.extend(format!("\" {argument}").encode_utf16());
        if command.len() > MAX_COMMAND_LENGTH {
            return Err(io::Error::other(
                "启动器路径过长，请移动到路径更短的目录后再开启自启。",
            ));
        }
        if !executable_exists(&self.executable)? {
            return Err(io::Error::other("找不到启动器的 EXE 文件。"));
        }
        command.push(0);
        Ok(command)
    }

    fn open_for_write(&self, create: bool) -> io::Result<Option<RegistryKey>> {
        let name = wide(&self.key);
        let mut key = HKEY::default();
        let status = unsafe {
            if create {
                RegCreateKeyExW(
                    HKEY_CURRENT_USER,
                    PCWSTR(name.as_ptr()),
                    None,
                    PCWSTR::null(),
                    REG_OPTION_NON_VOLATILE,
                    KEY_SET_VALUE,
                    None,
                    &mut key,
                    None,
                )
            } else {
                RegOpenKeyExW(
                    HKEY_CURRENT_USER,
                    PCWSTR(name.as_ptr()),
                    None,
                    KEY_SET_VALUE,
                    &mut key,
                )
            }
        };
        if missing(status) {
            return Ok(None);
        }
        check(status)?;
        Ok(Some(RegistryKey(key)))
    }
}

struct RegistryKey(HKEY);
impl Drop for RegistryKey {
    fn drop(&mut self) {
        let _ = unsafe { RegCloseKey(self.0) };
    }
}

fn check(status: WIN32_ERROR) -> io::Result<()> {
    if status.0 == 0 {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(status.0 as i32))
    }
}

fn missing(status: WIN32_ERROR) -> bool {
    status == ERROR_FILE_NOT_FOUND || status == ERROR_PATH_NOT_FOUND
}

fn executable_exists(path: &Path) -> io::Result<bool> {
    match path.metadata() {
        Ok(metadata) => Ok(metadata.is_file()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

fn same_path(first: &Path, second: &Path) -> bool {
    eq_ignore_case(first.as_os_str(), second.as_os_str())
}

fn recognized_launcher(target: &Target) -> bool {
    // A missing copy can only be identified by its published filename.
    published_filename(&target.path) || (target.available && has_launcher_product(&target.path))
}

fn published_filename(path: &Path) -> bool {
    let Some(name) = path.file_stem().and_then(OsStr::to_str) else {
        return false;
    };
    let name = name.to_ascii_lowercase();
    if matches!(name.as_str(), "codexproxylauncher" | "codex-proxy-launcher") {
        return true;
    }
    let Some((version, runtime)) = name
        .strip_prefix("codexproxylauncher-")
        .and_then(|name| name.split_once("-win-"))
    else {
        return false;
    };
    matches!(
        runtime,
        "x64" | "arm64" | "x64-net48" | "x64-net10" | "arm64-net10"
    ) && version.split('.').count() == 3
        && version.split('.').all(|part| {
            !part.is_empty() && part.bytes().all(|character| character.is_ascii_digit())
        })
}

fn has_launcher_product(path: &Path) -> bool {
    let path = wide(path);
    let length = unsafe { GetFileVersionInfoSizeW(PCWSTR(path.as_ptr()), None) };
    if length == 0 {
        return false;
    }
    let mut info = vec![0u32; (length as usize).div_ceil(std::mem::size_of::<u32>())];
    if unsafe {
        GetFileVersionInfoW(
            PCWSTR(path.as_ptr()),
            None,
            length,
            info.as_mut_ptr().cast(),
        )
    }
    .is_err()
    {
        return false;
    }
    let Some(translations) = version_value(&info, r"\VarFileInfo\Translation", true) else {
        return false;
    };
    translations.as_chunks::<2>().0.iter().any(|translation| {
        let block = format!(
            r"\StringFileInfo\{:04x}{:04x}\ProductName",
            translation[0], translation[1]
        );
        version_value(&info, &block, false).is_some_and(|value| {
            let value = OsString::from_wide(value.strip_suffix(&[0]).unwrap_or(value));
            ["CodexProxyLauncher", "Codex Proxy Launcher"]
                .iter()
                .any(|product| eq_ignore_case(&value, OsStr::new(product)))
        })
    })
}

fn version_value<'a>(info: &'a [u32], key: &str, length_in_bytes: bool) -> Option<&'a [u16]> {
    let key = wide(key);
    let mut data = std::ptr::null_mut();
    let mut length = 0;
    if !unsafe {
        VerQueryValueW(
            info.as_ptr().cast(),
            PCWSTR(key.as_ptr()),
            &mut data,
            &mut length,
        )
    }
    .as_bool()
    {
        return None;
    }
    let length = if length_in_bytes { length / 2 } else { length } as usize;
    let offset = (data as usize).checked_sub(info.as_ptr() as usize)?;
    let end = offset.checked_add(length.checked_mul(std::mem::size_of::<u16>())?)?;
    if end > std::mem::size_of_val(info) || offset % std::mem::align_of::<u16>() != 0 {
        return None;
    }
    // The checked range belongs to the aligned version resource buffer.
    Some(unsafe {
        std::slice::from_raw_parts(info.as_ptr().cast::<u8>().add(offset).cast(), length)
    })
}

fn parse_command(value: &[u16]) -> Option<(PathBuf, bool)> {
    if value.len() > MAX_COMMAND_LENGTH || value.contains(&0) {
        return None;
    }
    let quoted = value.strip_prefix(&[b'"' as u16])?;
    let quote = quoted
        .iter()
        .position(|character| *character == b'"' as u16)?;
    let path = PathBuf::from(OsString::from_wide(&quoted[..quote]));
    let argument = String::from_utf16(&quoted[quote + 1..]).ok()?;
    if !argument.starts_with([' ', '\t']) || !is_executable_path(&path) {
        return None;
    }
    let argument = argument.trim_matches([' ', '\t']);
    let legacy = argument.eq_ignore_ascii_case(TRAY_ARGUMENT);
    (legacy || argument.eq_ignore_ascii_case(SIGN_IN_ARGUMENT)).then_some((path, legacy))
}

fn is_executable_path(path: &Path) -> bool {
    path.is_absolute()
        && !path.components().any(|part| part == Component::ParentDir)
        && path
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case(OsStr::new("exe")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Registry::RegDeleteKeyW;

    struct TestKey(String);
    impl Drop for TestKey {
        fn drop(&mut self) {
            let _ = unsafe { RegDeleteKeyW(HKEY_CURRENT_USER, PCWSTR(wide(&self.0).as_ptr())) };
        }
    }

    fn write_command(registration: &Registration, command: &str) {
        let key = registration.open_for_write(true).unwrap().unwrap();
        let raw: Vec<u8> = wide(command)
            .into_iter()
            .flat_map(u16::to_le_bytes)
            .collect();
        check(unsafe {
            RegSetValueExW(
                key.0,
                PCWSTR(wide(VALUE_NAME).as_ptr()),
                None,
                REG_SZ,
                Some(&raw),
            )
        })
        .unwrap();
    }

    #[test]
    fn accepts_only_the_quoted_legacy_or_current_registration() {
        for (command, legacy) in [
            (r#""C:\Program Files\启动器.exe" --TRAY"#, true),
            (r#""C:\Launcher.exe" --boot"#, false),
        ] {
            assert_eq!(
                parse_command(&command.encode_utf16().collect::<Vec<_>>())
                    .unwrap()
                    .1,
                legacy
            );
        }
        for command in [
            r"C:\Launcher.exe --boot",
            r#""C:Launcher.exe" --boot"#,
            r#""C:\Launcher.exe" --boot --launch"#,
        ] {
            assert!(
                parse_command(&command.encode_utf16().collect::<Vec<_>>()).is_none(),
                "{command}"
            );
        }
    }

    #[test]
    fn a_launcher_with_a_custom_filename_is_recognized_by_its_version_resource() {
        let path = std::env::current_exe().unwrap();
        assert!(!published_filename(&path));
        assert!(recognized_launcher(&Target {
            path,
            tray_only: true,
            available: true,
        }));
    }

    fn fixture(name: &str) -> (tempfile::TempDir, TestKey, Registration) {
        let fixture = tempfile::tempdir().unwrap();
        let key = TestKey(format!(
            r"Software\CodexProxyLauncher.Tests.{}.{name}",
            std::process::id()
        ));
        let exe = fixture.path().join("启动 器.exe");
        std::fs::write(&exe, b"fixture").unwrap();
        let registration = Registration {
            key: key.0.clone(),
            executable: exe,
        };
        (fixture, key, registration)
    }

    #[test]
    fn repairs_a_missing_old_file_while_preserving_tray_only_startup() {
        let (fixture, _key, registration) = fixture("repair");
        let old = fixture.path().join("CodexProxyLauncher.exe");
        assert_eq!(registration.read().unwrap(), Entry::MissingValue);
        assert!(!registration.status(true).enabled);
        write_command(&registration, &format!("\"{}\" --tray", old.display()));
        assert_eq!(
            registration.read().unwrap(),
            Entry::Registered(Target {
                path: old,
                tray_only: true,
                available: false,
            })
        );
        assert!(!registration.status(false).enabled);
        assert!(registration.status(true).enabled);
        assert!(registration.status(true).enabled);
        let entry = registration.read().unwrap();
        assert!(matches!(entry, Entry::Registered(target)
            if target.path == registration.executable && target.tray_only && target.available));
    }

    #[test]
    fn the_installer_migrates_an_existing_registration_idempotently_and_leaves_missing_off() {
        let (fixture, _key, registration) = fixture("install");
        registration.transfer_for_install().unwrap();
        assert_eq!(registration.read().unwrap(), Entry::MissingValue);
        let old = fixture
            .path()
            .join("CodexProxyLauncher-0.1.0-win-x64-net48.exe");
        std::fs::write(&old, b"fixture").unwrap();
        for argument in ["--tray", "--boot"] {
            write_command(&registration, &format!("\"{}\" {argument}", old.display()));
            let status = registration.status(true);
            assert!(status.enabled && status.can_switch);
            assert_eq!(status.registered_path.as_deref(), old.to_str());
            registration.transfer_for_install().unwrap();
            let entry = registration.read().unwrap();
            assert!(
                matches!(&entry, Entry::Registered(target) if target.path == registration.executable
                && target.tray_only == (argument == "--tray"))
            );
            registration.transfer_for_install().unwrap();
            assert!(registration.status(true).enabled);
            assert_eq!(registration.read().unwrap(), entry);
        }
    }

    #[test]
    fn switching_checks_the_displayed_path_and_preserves_a_replaced_or_unrecognized_entry() {
        let (fixture, _key, registration) = fixture("switch");
        let old = fixture
            .path()
            .join("CodexProxyLauncher-0.1.0-win-x64-net48.exe");
        std::fs::write(&old, b"fixture").unwrap();
        write_command(&registration, &format!("\"{}\" --tray", old.display()));
        let seen = registration.read().unwrap();
        let other = fixture.path().join("CodexProxyLauncher-0.2.0-win-x64.exe");
        write_command(&registration, &format!("\"{}\" --boot", other.display()));
        let replacement = registration.read().unwrap();
        assert!(
            registration
                .switch(&old)
                .warning
                .unwrap()
                .contains("已变化")
        );
        assert!(registration.write_command(true, Some(&seen)).is_err());
        assert_eq!(registration.read().unwrap(), replacement);
        let result = registration.switch(&other);
        assert!(result.enabled && !result.can_switch);
        assert!(result.warning.is_none());
        assert_eq!(
            result.registered_path.as_deref(),
            registration.executable.to_str()
        );

        let external = fixture.path().join("unrelated.exe");
        std::fs::write(&external, b"another program").unwrap();
        write_command(&registration, &format!("\"{}\" --tray", external.display()));
        let external_entry = registration.read().unwrap();
        assert!(registration.transfer_for_install().is_err());
        assert!(registration.switch(&external).warning.is_some());
        assert!(!registration.status(true).can_switch);
        assert_eq!(registration.read().unwrap(), external_entry);

        write_command(&registration, "not a valid launcher command");
        assert!(registration.transfer_for_install().is_err());
        assert_eq!(registration.read().unwrap(), Entry::InvalidCommand);
    }

    #[test]
    fn an_unusable_destination_leaves_the_existing_command_in_place() {
        let (fixture, _key, registration) = fixture("destination");
        let old = fixture.path().join("CodexProxyLauncher.exe");
        write_command(&registration, &format!("\"{}\" --boot", old.display()));
        let previous = registration.read().unwrap();
        let overlong = Registration {
            key: registration.key.clone(),
            executable: fixture.path().join(format!("{}.exe", "a".repeat(260))),
        };
        assert!(
            overlong
                .transfer_for_install()
                .unwrap_err()
                .to_string()
                .contains("路径过长")
        );
        assert_eq!(registration.read().unwrap(), previous);
        assert!(registration.change(false).can_edit);
        assert_eq!(registration.read().unwrap(), Entry::MissingValue);
        assert!(registration.change(true).enabled);
        assert!(
            matches!(registration.read().unwrap(), Entry::Registered(target)
            if target.path == registration.executable && !target.tray_only)
        );
    }
}
