use crate::{
    cli::{SIGN_IN_ARGUMENT, TRAY_ARGUMENT},
    win::{eq_ignore_case, wide},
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

#[derive(Debug, Eq, PartialEq)]
enum Entry {
    MissingValue,
    InvalidCommand,
    MissingExecutable(PathBuf),
    Registered { path: PathBuf, legacy: bool },
}

#[derive(Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StartupStatus {
    pub enabled: bool,
    pub can_edit: bool,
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
            self.repair().map(|_| ())
        } else {
            Ok(())
        };
        self.status_after(result, "无法读取或修复 Windows 登录启动项。")
    }

    pub fn change(&self, enabled: bool) -> StartupStatus {
        self.status_after(self.set_enabled(enabled), "无法更新 Windows 登录启动项。")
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
            Ok(entry) => StartupStatus {
                enabled: matches!(entry, Entry::Registered { .. }),
                can_edit: true,
                warning: warning.or_else(|| match entry {
                    Entry::InvalidCommand => Some("Windows 登录启动项无效，开启开关可重新登记。".into()),
                    Entry::MissingExecutable(path) => Some(format!("Windows 登录启动文件已不存在。\n{}", path.display())),
                    Entry::Registered { path, .. } if !self.is_current(&path) => Some(format!(
                        "登录时将运行另一位置的启动器。关闭「登录自启」后重新开启可切换到此版本。\n{}", path.display()
                    )),
                    _ => None,
                }),
            },
            Err(_) => StartupStatus { warning, ..StartupStatus::default() },
        }
    }

    fn is_current(&self, path: &Path) -> bool {
        eq_ignore_case(self.executable.as_os_str(), path.as_os_str())
    }

    fn repair(&self) -> io::Result<bool> {
        let needs_repair = match self.read()? {
            Entry::MissingExecutable(_) => true,
            Entry::Registered { path, legacy: true } => self.is_current(&path),
            _ => false,
        };
        if needs_repair {
            self.set_enabled(true)?;
        }
        Ok(needs_repair)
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
        let Some((path, legacy)) = parse_command(text) else {
            return Ok(Entry::InvalidCommand);
        };
        Ok(if executable_exists(&path)? {
            Entry::Registered { path, legacy }
        } else {
            Entry::MissingExecutable(path)
        })
    }

    fn set_enabled(&self, enabled: bool) -> io::Result<()> {
        let value = wide(VALUE_NAME);
        if enabled {
            let command = self.command()?;
            let key = self
                .open_for_write(true)?
                .ok_or_else(|| io::Error::other("无法创建 Windows 登录启动项。"))?;
            let raw: Vec<u8> = command.into_iter().flat_map(u16::to_le_bytes).collect();
            check(unsafe {
                RegSetValueExW(key.0, PCWSTR(value.as_ptr()), None, REG_SZ, Some(&raw))
            })?;
        } else if let Some(key) = self.open_for_write(false)? {
            let status = unsafe { RegDeleteValueW(key.0, PCWSTR(value.as_ptr())) };
            if !missing(status) {
                check(status)?;
            }
        }
        let saved = match self.read()? {
            Entry::Registered {
                path,
                legacy: false,
            } => enabled && self.is_current(&path),
            Entry::MissingValue => !enabled,
            _ => false,
        };
        if !saved {
            return Err(io::Error::other("Windows 登录启动项未保存为所选设置。"));
        }
        Ok(())
    }

    fn command(&self) -> io::Result<Vec<u16>> {
        if !is_executable_path(&self.executable) {
            return Err(io::Error::other("无法确定启动器的 EXE 路径。"));
        }
        let mut command = vec![b'"' as u16];
        command.extend(self.executable.as_os_str().encode_wide());
        command.extend(format!("\" {SIGN_IN_ARGUMENT}").encode_utf16());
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
    fn repairs_stale_entries_and_reports_a_different_live_installation_in_a_real_registry_key() {
        let fixture = tempfile::tempdir().unwrap();
        let key = TestKey(format!(
            r"Software\CodexProxyLauncher.Tests.{}",
            std::process::id()
        ));
        let exe = fixture.path().join("启动 器.exe");
        let old = fixture.path().join("previous.exe");
        std::fs::write(&exe, b"fixture").unwrap();
        let registration = Registration {
            key: key.0.clone(),
            executable: exe.clone(),
        };
        assert_eq!(registration.read().unwrap(), Entry::MissingValue);
        assert!(!registration.status(true).enabled);
        write_command(&registration, &format!("\"{}\" --tray", old.display()));
        assert_eq!(
            registration.read().unwrap(),
            Entry::MissingExecutable(old.clone())
        );
        assert!(!registration.status(false).enabled);
        assert!(registration.status(true).enabled);
        assert_eq!(
            registration.read().unwrap(),
            Entry::Registered {
                path: exe,
                legacy: false
            }
        );

        std::fs::write(&old, b"fixture").unwrap();
        write_command(&registration, &format!("\"{}\" --tray", old.display()));
        assert!(
            registration
                .status(true)
                .warning
                .unwrap()
                .contains("另一位置")
        );
        assert!(registration.change(false).can_edit);
        let overlong = Registration {
            key: key.0.clone(),
            executable: fixture.path().join(format!("{}.exe", "a".repeat(260))),
        };
        assert!(overlong.change(true).warning.unwrap().contains("路径过长"));
    }
}
