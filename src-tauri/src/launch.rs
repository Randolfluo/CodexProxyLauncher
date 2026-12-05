use crate::win::{Handle, LAUNCH_MUTEX, MutexOwner, ordinal_eq, wide};
use std::{
    ffi::OsString,
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant},
};
use windows::{
    ApplicationModel::Package,
    Management::Deployment::PackageManager,
    Win32::{
        Foundation::{
            ERROR_INVALID_PARAMETER, ERROR_NO_MORE_FILES, RPC_E_CHANGED_MODE, WAIT_OBJECT_0,
            WAIT_TIMEOUT,
        },
        Storage::Packaging::Appx::{AppxFactory, IAppxFactory},
        System::{
            Com::{
                CLSCTX_INPROC_SERVER, CLSCTX_LOCAL_SERVER, CoCreateInstance, CoTaskMemFree,
                STGM_READ,
            },
            Diagnostics::ToolHelp::{
                CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
                TH32CS_SNAPPROCESS,
            },
            RemoteDesktop::ProcessIdToSessionId,
            Threading::{
                OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
                PROCESS_SYNCHRONIZE, PROCESS_TERMINATE, QueryFullProcessImageNameW,
                TerminateProcess, WaitForSingleObject,
            },
            WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize},
        },
        UI::Shell::{
            AO_NONE, ApplicationActivationManager, IApplicationActivationManager,
            SHCreateStreamOnFileW,
        },
    },
    core::{HSTRING, PCWSTR, PWSTR},
};

const PACKAGE_NAME: &str = "OpenAI.Codex";
const CLEANUP_TIMEOUT: Duration = Duration::from_secs(10);
const RESCAN_DELAY: Duration = Duration::from_millis(100);
const MISSING_APP: &str = "找不到已注册的 Codex 应用 ID。";

pub enum Operation {
    Launch {
        proxy: String,
        app_id: String,
        restart: bool,
    },
    Cleanup,
}

#[derive(Debug, Eq, PartialEq)]
pub enum Outcome {
    Started { app_id: String, pid: u32 },
    AlreadyRunning,
    Busy,
    Cleaned,
    NoneToClean,
}

impl Outcome {
    pub fn exit_code(&self) -> u8 {
        match self {
            Self::Started { .. } | Self::Cleaned => 0,
            Self::AlreadyRunning => 3,
            Self::Busy => 4,
            Self::NoneToClean => 5,
        }
    }
}

pub fn execute(operation: Operation) -> Result<Outcome, String> {
    let Some(_exclusive) =
        MutexOwner::try_acquire(LAUNCH_MUTEX).map_err(|error| error.to_string())?
    else {
        return Ok(Outcome::Busy);
    };
    let _apartment =
        Apartment::enter().map_err(|error| format!("无法初始化 Windows 应用激活。\n{error}"))?;
    let session = session_id(std::process::id()).map_err(|error| error.to_string())?;
    apply(
        &mut WindowsPlatform {
            packages: None,
            session,
        },
        operation,
        CLEANUP_TIMEOUT,
    )
}

trait Platform {
    type Process: ProcessHandle;

    fn candidates(&self) -> Result<Vec<Candidate>, String>;
    fn install_roots(&mut self) -> Result<Option<Vec<Vec<u16>>>, String>;
    fn open(&self, pid: u32, for_termination: bool) -> Result<Option<Self::Process>, String>;
    fn app_id(&mut self) -> Result<Option<String>, String>;
    fn activate(&self, app_id: &str, arguments: &str) -> Result<u32, String>;
    fn current_session(&self) -> u32;
}

trait ProcessHandle {
    fn session(&self) -> Result<u32, String>;
    fn image(&self) -> Result<Vec<u16>, String>;
    fn exited(&self) -> Result<bool, String>;
    fn terminate(&self) -> Result<(), String>;
}

#[derive(Clone, Debug)]
struct Candidate {
    pid: u32,
    name: String,
}

fn apply(
    platform: &mut impl Platform,
    operation: Operation,
    timeout: Duration,
) -> Result<Outcome, String> {
    match operation {
        Operation::Cleanup => Ok(if stop(platform, timeout)? {
            Outcome::Cleaned
        } else {
            Outcome::NoneToClean
        }),
        Operation::Launch {
            proxy,
            app_id,
            restart,
        } => {
            if !restart && !scan(platform, None)?.is_empty() {
                return Ok(Outcome::AlreadyRunning);
            }
            // Resolve the target before any existing process is stopped.
            let app_id = if app_id.is_empty() {
                platform.app_id()?.ok_or(MISSING_APP)?
            } else {
                app_id
            };
            if restart {
                stop(platform, timeout)?;
            } else if !scan(platform, None)?.is_empty() {
                return Ok(Outcome::AlreadyRunning);
            }
            let arguments = activation_arguments(&proxy);
            let pid = platform.activate(&app_id, &arguments)?;
            Ok(Outcome::Started { app_id, pid })
        }
    }
}

fn stop(platform: &mut impl Platform, timeout: Duration) -> Result<bool, String> {
    let deadline = Instant::now() + timeout;
    let mut had_processes = false;
    loop {
        let running = scan(platform, Some(deadline))?;
        if running.is_empty() {
            return Ok(had_processes);
        }
        had_processes = true;
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            let running = scan(platform, None)?;
            if running.is_empty() {
                return Ok(true);
            }
            let names = running
                .iter()
                .map(|process| format!("{} (PID {})", process.name, process.pid))
                .collect::<Vec<_>>()
                .join("\n");
            return Err(format!("请在任务管理器中结束以下进程，然后重试。\n{names}"));
        }
        thread::sleep(remaining.min(RESCAN_DELAY));
    }
}

fn scan(platform: &mut impl Platform, deadline: Option<Instant>) -> Result<Vec<Candidate>, String> {
    if platform.current_session() == 0 {
        return Ok(Vec::new());
    }
    let mut candidates = platform.candidates()?;
    if candidates.is_empty() {
        return Ok(candidates);
    }
    candidates.sort_by_key(|candidate| !candidate.name.eq_ignore_ascii_case("ChatGPT"));
    let Some(roots) = platform.install_roots()? else {
        return Ok(Vec::new());
    };
    let session = platform.current_session();
    Ok(candidates
        .into_iter()
        .filter(|candidate| {
            let state = inspect(platform, candidate.pid, &roots, session, false);
            if state == ProcessState::Running && deadline.is_some_and(|end| Instant::now() < end) {
                inspect(platform, candidate.pid, &roots, session, true) != ProcessState::Absent
            } else {
                state != ProcessState::Absent
            }
        })
        .collect())
}

#[derive(PartialEq, Eq)]
enum ProcessState {
    Absent,
    Running,
    Pending,
}

fn inspect(
    platform: &impl Platform,
    pid: u32,
    roots: &[Vec<u16>],
    session: u32,
    terminate: bool,
) -> ProcessState {
    use ProcessState::{Absent, Pending, Running};

    let result = (|| {
        let Some(process) = platform.open(pid, terminate)? else {
            return Ok::<_, String>(Absent);
        };
        if process.exited()? || process.session()? != session {
            return Ok(Absent);
        }
        let image = process.image()?;
        let filename = OsString::from_wide(&image);
        let stem = Path::new(&filename)
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or("");
        if !candidate_name(stem) {
            return Ok(Absent);
        }
        if roots.is_empty() {
            return Ok(Pending);
        }
        if !roots.iter().any(|root| {
            image
                .get(..root.len())
                .is_some_and(|prefix| ordinal_eq(prefix, root))
        }) {
            return Ok(Absent);
        }
        if terminate {
            // The same handle supplies the verified executable path and receives termination.
            process.terminate()?;
            return Ok(Pending);
        }
        Ok(Running)
    })();
    result.unwrap_or(Pending)
}

fn candidate_name(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    (name.contains("codex") || name.contains("chatgpt")) && name != "codexproxylauncher"
}

fn activation_arguments(proxy: &str) -> String {
    let switch = format!("--proxy-server={proxy}");
    let switch = if proxy.chars().any(|ch| ch.is_whitespace() || ch == '"') {
        quote_argument(&switch)
    } else {
        switch
    };
    format!("{switch} --proxy-bypass-list=localhost;127.0.0.1;::1")
}

fn quote_argument(value: &str) -> String {
    let mut quoted = String::from("\"");
    let mut slashes = 0;
    for ch in value.chars() {
        if ch == '\\' {
            slashes += 1;
            continue;
        }
        quoted.extend(std::iter::repeat_n(
            '\\',
            if ch == '"' { slashes * 2 + 1 } else { slashes },
        ));
        quoted.push(ch);
        slashes = 0;
    }
    quoted.extend(std::iter::repeat_n('\\', slashes * 2));
    quoted.push('"');
    quoted
}

struct WindowsPlatform {
    packages: Option<Vec<Package>>,
    session: u32,
}

impl WindowsPlatform {
    fn codex_packages(&mut self) -> windows::core::Result<&[Package]> {
        if self.packages.is_none() {
            let packages = PackageManager::new()?.FindPackagesByUserSecurityId(&HSTRING::new())?;
            let matching = packages
                .into_iter()
                .filter(|package| {
                    package
                        .Id()
                        .and_then(|id| id.Name())
                        .is_ok_and(|name| name.to_string_lossy().eq_ignore_ascii_case(PACKAGE_NAME))
                })
                .collect();
            self.packages = Some(matching);
        }
        Ok(self.packages.as_deref().unwrap_or_default())
    }
}

impl Platform for WindowsPlatform {
    type Process = WindowsProcess;

    fn candidates(&self) -> Result<Vec<Candidate>, String> {
        let mut candidates = Vec::new();
        let snapshot = Handle(
            unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }
                .map_err(|error| error.to_string())?,
        );
        let mut row = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut result = unsafe { Process32FirstW(snapshot.0, &mut row) };
        loop {
            match result {
                Ok(()) => {}
                Err(error) if error.code() == ERROR_NO_MORE_FILES.to_hresult() => {
                    return Ok(candidates);
                }
                Err(error) => return Err(error.to_string()),
            }
            let pid = row.th32ProcessID;
            let name = String::from_utf16_lossy(
                row.szExeFile
                    .split(|unit| *unit == 0)
                    .next()
                    .unwrap_or_default(),
            );
            let name = name.trim_end_matches(".exe").trim_end_matches(".EXE");
            if pid != std::process::id()
                && candidate_name(name)
                && session_id(pid).is_ok_and(|session| session == self.session)
            {
                candidates.push(Candidate {
                    pid,
                    name: name.into(),
                });
            }
            result = unsafe { Process32NextW(snapshot.0, &mut row) };
        }
    }

    fn install_roots(&mut self) -> Result<Option<Vec<Vec<u16>>>, String> {
        let packages = self
            .codex_packages()
            .map_err(|error| format!("无法查询 Codex 的安装位置。\n{error}"))?;
        if packages.is_empty() {
            return Ok(None);
        }
        let roots = packages
            .iter()
            .filter_map(|package| installed_path(package).ok())
            .map(|path| {
                let mut path: Vec<u16> = path.as_os_str().encode_wide().collect();
                while path
                    .last()
                    .is_some_and(|ch| *ch == b'\\' as u16 || *ch == b'/' as u16)
                {
                    path.pop();
                }
                path.push(b'\\' as u16);
                path
            })
            .collect();
        Ok(Some(roots))
    }

    fn open(&self, pid: u32, for_termination: bool) -> Result<Option<WindowsProcess>, String> {
        let mut access = PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE;
        if for_termination {
            access |= PROCESS_TERMINATE;
        }
        match unsafe { OpenProcess(access, false, pid) } {
            Ok(handle) => Ok(Some(WindowsProcess {
                handle: Handle(handle),
                pid,
            })),
            Err(error) if error.code() == ERROR_INVALID_PARAMETER.to_hresult() => Ok(None),
            Err(error) => Err(error.to_string()),
        }
    }

    fn app_id(&mut self) -> Result<Option<String>, String> {
        let packages = self.codex_packages().map_err(|error| error.to_string())?;
        for package in packages {
            if let Ok(entries) = package.GetAppListEntries() {
                for entry in entries {
                    if let Ok(id) = entry.AppUserModelId()
                        && !id.is_empty()
                    {
                        return Ok(Some(id.to_string_lossy()));
                    }
                }
            }
        }
        if let Some(package) = packages.first() {
            return manifest_app_id(package).map_err(|error| format!("{MISSING_APP}\n{error}"));
        }
        Ok(None)
    }

    fn activate(&self, app_id: &str, arguments: &str) -> Result<u32, String> {
        let app_id = wide(app_id);
        let arguments = wide(arguments);
        unsafe {
            let activation: IApplicationActivationManager =
                CoCreateInstance(&ApplicationActivationManager, None, CLSCTX_LOCAL_SERVER)
                    .map_err(|error| error.to_string())?;
            activation
                .ActivateApplication(PCWSTR(app_id.as_ptr()), PCWSTR(arguments.as_ptr()), AO_NONE)
                .map_err(|error| error.to_string())
        }
    }

    fn current_session(&self) -> u32 {
        self.session
    }
}

fn installed_path(package: &Package) -> windows::core::Result<PathBuf> {
    let path = package
        .InstalledPath()
        .or_else(|_| package.InstalledLocation()?.Path())?;
    Ok(PathBuf::from(OsString::from_wide(&path)))
}

fn manifest_app_id(package: &Package) -> windows::core::Result<Option<String>> {
    let manifest = wide(installed_path(package)?.join("AppxManifest.xml"));
    unsafe {
        let input = SHCreateStreamOnFileW(PCWSTR(manifest.as_ptr()), STGM_READ.0)?;
        let factory: IAppxFactory = CoCreateInstance(&AppxFactory, None, CLSCTX_INPROC_SERVER)?;
        let reader = factory.CreateManifestReader(&input)?;
        let applications = reader.GetApplications()?;
        if !applications.GetHasCurrent()?.as_bool() {
            return Ok(None);
        }
        let app = applications.GetCurrent()?.GetAppUserModelId()?;
        let aumid = String::from_utf16_lossy(app.as_wide());
        CoTaskMemFree(Some(app.0.cast()));
        Ok((!aumid.is_empty()).then_some(aumid))
    }
}

struct Apartment(bool);

impl Apartment {
    fn enter() -> windows::core::Result<Self> {
        match unsafe { RoInitialize(RO_INIT_MULTITHREADED) } {
            Ok(()) => Ok(Self(true)),
            Err(error) if error.code() == RPC_E_CHANGED_MODE => Ok(Self(false)),
            Err(error) => Err(error),
        }
    }
}

impl Drop for Apartment {
    fn drop(&mut self) {
        if self.0 {
            unsafe { RoUninitialize() };
        }
    }
}

fn session_id(pid: u32) -> windows::core::Result<u32> {
    let mut session = 0;
    unsafe { ProcessIdToSessionId(pid, &mut session)? };
    Ok(session)
}

struct WindowsProcess {
    handle: Handle,
    pid: u32,
}

impl ProcessHandle for WindowsProcess {
    fn session(&self) -> Result<u32, String> {
        session_id(self.pid).map_err(|error| error.to_string())
    }

    fn image(&self) -> Result<Vec<u16>, String> {
        let mut buffer = vec![0; 32768];
        let mut size = buffer.len() as u32;
        unsafe {
            QueryFullProcessImageNameW(
                self.handle.0,
                PROCESS_NAME_WIN32,
                PWSTR(buffer.as_mut_ptr()),
                &mut size,
            )
        }
        .map_err(|error| error.to_string())?;
        buffer.truncate(size as usize);
        Ok(buffer)
    }

    fn exited(&self) -> Result<bool, String> {
        match unsafe { WaitForSingleObject(self.handle.0, 0) } {
            WAIT_OBJECT_0 => Ok(true),
            WAIT_TIMEOUT => Ok(false),
            _ => Err(windows::core::Error::from_thread().to_string()),
        }
    }

    fn terminate(&self) -> Result<(), String> {
        match unsafe { TerminateProcess(self.handle.0, 1) } {
            Ok(()) => Ok(()),
            Err(_) if self.exited().unwrap_or(false) => Ok(()),
            Err(error) => Err(error.to_string()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::RefCell, collections::BTreeMap, rc::Rc};

    const INSTALL: &str = r"C:\Program Files\WindowsApps\OpenAI.Codex_fixture\";

    struct Fixture {
        processes: BTreeMap<u32, Rc<RefCell<FakeProcess>>>,
        stopped: Rc<RefCell<Vec<u32>>>,
        activations: RefCell<Vec<(String, String)>>,
        app_id: Option<String>,
        package_installed: bool,
    }

    impl Fixture {
        fn new() -> Self {
            Self {
                processes: BTreeMap::new(),
                stopped: Rc::default(),
                activations: RefCell::default(),
                app_id: Some("OpenAI.Codex_fixture!App".into()),
                package_installed: true,
            }
        }

        fn add(&mut self, pid: u32, image: &str) -> Rc<RefCell<FakeProcess>> {
            let process = Rc::new(RefCell::new(FakeProcess {
                image: image.into(),
                replacement: None,
                session: 9,
                exited: false,
                deny_query: false,
                deny_termination: false,
                stalls: false,
                appears_after: None,
            }));
            self.processes.insert(pid, Rc::clone(&process));
            process
        }

        fn installed(&mut self, pid: u32, name: &str) -> Rc<RefCell<FakeProcess>> {
            self.add(pid, &format!("{INSTALL}app\\{name}.exe"))
        }
    }

    struct FakeProcess {
        image: String,
        replacement: Option<String>,
        session: u32,
        exited: bool,
        deny_query: bool,
        deny_termination: bool,
        stalls: bool,
        appears_after: Option<u32>,
    }

    struct FakeHandle {
        pid: u32,
        process: Rc<RefCell<FakeProcess>>,
        stopped: Rc<RefCell<Vec<u32>>>,
        verified: RefCell<bool>,
    }

    impl ProcessHandle for FakeHandle {
        fn session(&self) -> Result<u32, String> {
            Ok(self.process.borrow().session)
        }
        fn image(&self) -> Result<Vec<u16>, String> {
            *self.verified.borrow_mut() = true;
            Ok(self.process.borrow().image.encode_utf16().collect())
        }
        fn exited(&self) -> Result<bool, String> {
            Ok(self.process.borrow().exited)
        }
        fn terminate(&self) -> Result<(), String> {
            assert!(
                *self.verified.borrow(),
                "Termination must reuse the verified handle."
            );
            let mut process = self.process.borrow_mut();
            if !process.stalls {
                process.exited = true;
                self.stopped.borrow_mut().push(self.pid);
            }
            Ok(())
        }
    }

    impl Platform for Fixture {
        type Process = FakeHandle;

        fn candidates(&self) -> Result<Vec<Candidate>, String> {
            Ok(self
                .processes
                .iter()
                .filter_map(|(&pid, process)| {
                    let process = process.borrow();
                    let visible = process
                        .appears_after
                        .is_none_or(|parent| self.stopped.borrow().contains(&parent));
                    let name = Path::new(&process.image).file_stem()?.to_str()?;
                    (!process.exited && visible && candidate_name(name)).then_some(Candidate {
                        pid,
                        name: name.into(),
                    })
                })
                .collect())
        }
        fn install_roots(&mut self) -> Result<Option<Vec<Vec<u16>>>, String> {
            Ok(self
                .package_installed
                .then(|| vec![INSTALL.encode_utf16().collect()]))
        }
        fn open(&self, pid: u32, for_termination: bool) -> Result<Option<Self::Process>, String> {
            let process = self.processes.get(&pid).unwrap();
            {
                let mut data = process.borrow_mut();
                if data.deny_query || (for_termination && data.deny_termination) {
                    return Err("access denied".into());
                }
                if for_termination && let Some(path) = data.replacement.take() {
                    data.image = path;
                }
            }
            Ok(Some(FakeHandle {
                pid,
                process: Rc::clone(process),
                stopped: Rc::clone(&self.stopped),
                verified: RefCell::new(false),
            }))
        }
        fn app_id(&mut self) -> Result<Option<String>, String> {
            Ok(self.app_id.clone())
        }
        fn activate(&self, id: &str, args: &str) -> Result<u32, String> {
            self.activations.borrow_mut().push((id.into(), args.into()));
            Ok(42)
        }
        fn current_session(&self) -> u32 {
            9
        }
    }

    fn start(restart: bool) -> Operation {
        Operation::Launch {
            proxy: "http://127.0.0.1:7890".into(),
            app_id: String::new(),
            restart,
        }
    }

    #[test]
    fn default_launch_detects_running_codex_without_terminating_or_activating() {
        let mut fixture = Fixture::new();
        fixture.installed(10, "ChatGPT");
        assert_eq!(
            apply(&mut fixture, start(false), CLEANUP_TIMEOUT).unwrap(),
            Outcome::AlreadyRunning
        );
        assert!(fixture.stopped.borrow().is_empty());
        assert!(fixture.activations.borrow().is_empty());
    }

    #[test]
    fn explicit_restart_limits_cleanup_to_the_store_path_and_current_session_and_rescans() {
        let mut fixture = Fixture::new();
        fixture.installed(100, "codex");
        fixture.installed(101, "ChatGPT");
        fixture
            .installed(102, "codex-command-runner")
            .borrow_mut()
            .appears_after = Some(101);
        fixture.add(201, r"C:\Tools\Codex.exe");
        fixture.add(
            202,
            r"C:\Program Files\WindowsApps\OpenAI.Codex_fixture-other\ChatGPT.exe",
        );
        fixture.installed(203, "Codex").borrow_mut().session = 10;
        fixture.installed(204, "CodexProxyLauncher");
        assert_eq!(
            apply(&mut fixture, start(true), Duration::from_secs(1)).unwrap(),
            Outcome::Started {
                app_id: "OpenAI.Codex_fixture!App".into(),
                pid: 42,
            }
        );
        assert_eq!(*fixture.stopped.borrow(), [101, 100, 102]);
        assert_eq!(
            fixture.activations.borrow()[0],
            (
                "OpenAI.Codex_fixture!App".into(),
                "--proxy-server=http://127.0.0.1:7890 --proxy-bypass-list=localhost;127.0.0.1;::1"
                    .into(),
            )
        );
    }

    #[test]
    fn cleanup_rechecks_replacement_image_and_does_not_activate_anything() {
        let mut fixture = Fixture::new();
        fixture.installed(100, "Codex").borrow_mut().replacement =
            Some(r"C:\Tools\Codex.exe".into());
        fixture.installed(101, "ChatGPT");
        assert_eq!(
            apply(&mut fixture, Operation::Cleanup, Duration::from_secs(1)).unwrap(),
            Outcome::Cleaned
        );
        assert_eq!(*fixture.stopped.borrow(), [101]);
        assert!(fixture.activations.borrow().is_empty());
        assert_eq!(
            apply(&mut fixture, Operation::Cleanup, CLEANUP_TIMEOUT).unwrap(),
            Outcome::NoneToClean
        );
        fixture.package_installed = false;
        fixture.installed(102, "Codex");
        assert_eq!(
            apply(&mut fixture, Operation::Cleanup, CLEANUP_TIMEOUT).unwrap(),
            Outcome::NoneToClean
        );
    }

    #[test]
    fn unresolved_target_and_stalled_cleanup_do_not_activate() {
        let mut fixture = Fixture::new();
        fixture.app_id = None;
        fixture.installed(100, "Codex");
        assert_eq!(
            apply(&mut fixture, start(true), CLEANUP_TIMEOUT).unwrap_err(),
            MISSING_APP
        );
        assert!(fixture.stopped.borrow().is_empty());

        fixture.installed(101, "ChatGPT").borrow_mut().deny_query = true;
        fixture
            .installed(102, "codex-agent")
            .borrow_mut()
            .deny_termination = true;
        fixture.installed(103, "Codex").borrow_mut().stalls = true;
        let failure =
            apply(&mut fixture, Operation::Cleanup, Duration::from_millis(15)).unwrap_err();
        assert!(
            failure.contains("PID 101")
                && failure.contains("PID 102")
                && failure.contains("PID 103")
        );
        assert_eq!(*fixture.stopped.borrow(), [100]);
        assert!(fixture.activations.borrow().is_empty());
    }

    #[test]
    fn command_line_proxy_is_passed_as_one_argument() {
        let args = activation_arguments("http://host --extra");
        assert_eq!(
            args,
            "\"--proxy-server=http://host --extra\" --proxy-bypass-list=localhost;127.0.0.1;::1"
        );
    }

    #[test]
    fn real_process_handle_returns_its_windows_image_and_session() {
        let pid = std::process::id();
        let session = session_id(pid).unwrap();
        let system = WindowsPlatform {
            packages: None,
            session,
        };
        let process = system.open(pid, false).unwrap().unwrap();
        let executable: Vec<u16> = std::env::current_exe()
            .unwrap()
            .as_os_str()
            .encode_wide()
            .collect();
        assert!(ordinal_eq(&process.image().unwrap(), &executable));
        assert_eq!(process.session().unwrap(), session);
        assert!(!process.exited().unwrap());
    }

    #[test]
    fn real_store_catalog_can_resolve_codex_when_installed() {
        let _apartment = Apartment::enter().unwrap();
        let mut platform = WindowsPlatform {
            packages: None,
            session: session_id(std::process::id()).unwrap(),
        };
        let roots = platform.install_roots().unwrap();
        if let Some(roots) = roots {
            assert!(
                !roots.is_empty(),
                "The installed Store package must report its installation path."
            );
            let app_id = platform
                .app_id()
                .unwrap()
                .expect("The installed Store package must report an application ID.");
            assert!(
                app_id.to_ascii_lowercase().starts_with("openai.codex_") && app_id.contains('!')
            );
            println!(
                "The real OpenAI.Codex Store package reports an installation path and application ID."
            );
        } else {
            println!(
                "The Windows Store catalog is accessible. OpenAI.Codex is absent on this test host."
            );
        }
    }
}
