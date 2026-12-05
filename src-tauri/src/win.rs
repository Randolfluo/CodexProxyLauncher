use crate::cli::DesktopMode;
use std::{
    collections::hash_map::DefaultHasher,
    ffi::{OsStr, OsString},
    hash::{Hash, Hasher},
    io,
    marker::PhantomData,
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
    thread::{self, JoinHandle},
    time::Duration,
};
use windows::{
    Win32::{
        Foundation::{
            CloseHandle, ERROR_FILE_NOT_FOUND, HANDLE, HWND, LPARAM, S_OK, WAIT_ABANDONED,
            WAIT_FAILED, WAIT_OBJECT_0, WAIT_TIMEOUT, WPARAM,
        },
        Globalization::{CSTR_EQUAL, CompareStringOrdinal},
        System::{
            Com::CoTaskMemFree,
            Threading::{
                CreateEventW, CreateMutexW, EVENT_MODIFY_STATE, INFINITE, OpenEventW, ReleaseMutex,
                SetEvent, WaitForMultipleObjects, WaitForSingleObject,
            },
        },
        UI::{
            Controls::{
                TASKDIALOG_NOTIFICATIONS, TASKDIALOGCONFIG, TDCBF_CANCEL_BUTTON,
                TDF_ALLOW_DIALOG_CANCELLATION, TDF_CALLBACK_TIMER, TDM_CLICK_BUTTON, TDN_TIMER,
                TaskDialogIndirect,
            },
            Shell::{FOLDERID_LocalAppData, KF_FLAG_DEFAULT, SHGetKnownFolderPath},
            WindowsAndMessaging::{
                IDCANCEL, MB_ICONERROR, MB_ICONINFORMATION, MB_OK, MessageBoxW, SendMessageW,
            },
        },
    },
    core::{HRESULT, PCWSTR},
};

pub const TITLE: &str = "Codex Proxy Launcher";
pub const LAUNCH_MUTEX: &str = r"Local\CodexProxyLauncher.Launch";
const TRAY_MUTEX: &str = r"Local\CodexProxyLauncher.Tray";
const ACTIVATE_EVENT: &str = r"Local\CodexProxyLauncher.ShowSettings";

pub fn wide(text: impl AsRef<OsStr>) -> Vec<u16> {
    text.as_ref().encode_wide().chain(Some(0)).collect()
}

pub fn eq_ignore_case(first: &OsStr, second: &OsStr) -> bool {
    let first: Vec<u16> = first.encode_wide().collect();
    let second: Vec<u16> = second.encode_wide().collect();
    ordinal_eq(&first, &second)
}

pub fn ordinal_eq(first: &[u16], second: &[u16]) -> bool {
    first.len() == second.len()
        && unsafe { CompareStringOrdinal(first, second, true) } == CSTR_EQUAL
}

pub struct Handle(pub HANDLE);

// Kernel event, snapshot and process handles can be waited on and closed across threads.
unsafe impl Send for Handle {}
unsafe impl Sync for Handle {}

impl Drop for Handle {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.0) };
    }
}

pub struct MutexOwner {
    handle: Handle,
    thread_affine: PhantomData<Rc<()>>,
}

impl MutexOwner {
    pub fn try_acquire(name: &str) -> windows::core::Result<Option<Self>> {
        Self::acquire_for(name, 0)
    }

    pub fn acquire_for(name: &str, milliseconds: u32) -> windows::core::Result<Option<Self>> {
        let name = wide(name);
        let handle = Handle(unsafe { CreateMutexW(None, false, PCWSTR(name.as_ptr()))? });
        match unsafe { WaitForSingleObject(handle.0, milliseconds) } {
            WAIT_OBJECT_0 | WAIT_ABANDONED => Ok(Some(Self {
                handle,
                thread_affine: PhantomData,
            })),
            WAIT_TIMEOUT => Ok(None),
            _ => Err(windows::core::Error::from_thread()),
        }
    }
}

impl Drop for MutexOwner {
    fn drop(&mut self) {
        let _ = unsafe { ReleaseMutex(self.handle.0) };
    }
}

pub struct DesktopInstance {
    activation: Arc<Handle>,
    legacy_activation: Arc<Handle>,
    _mutex: MutexOwner,
}

#[derive(Clone, Copy)]
struct DesktopNames<'a> {
    mutex: &'a str,
    legacy_event: &'a str,
    event: &'a str,
}

enum DesktopAttempt {
    Started(DesktopInstance),
    Activated,
    Busy,
}

impl DesktopNames<'_> {
    fn probe(self, mode: DesktopMode) -> windows::core::Result<DesktopAttempt> {
        if let Some(owner) = MutexOwner::try_acquire(self.mutex)? {
            return Ok(DesktopAttempt::Started(DesktopInstance {
                activation: named_event(self.event)?,
                legacy_activation: named_event(self.legacy_event)?,
                _mutex: owner,
            }));
        }
        if mode == DesktopMode::Interactive && signal_existing(self.event)? {
            return Ok(DesktopAttempt::Activated);
        }
        Ok(DesktopAttempt::Busy)
    }
}

fn named_event(name: &str) -> windows::core::Result<Arc<Handle>> {
    let name = wide(name);
    let handle = unsafe { CreateEventW(None, false, false, PCWSTR(name.as_ptr()))? };
    Ok(Arc::new(Handle(handle)))
}

fn signal_existing(name: &str) -> windows::core::Result<bool> {
    let name = wide(name);
    let handle = match unsafe { OpenEventW(EVENT_MODIFY_STATE, false, PCWSTR(name.as_ptr())) } {
        Ok(handle) => Handle(handle),
        Err(error) if error.code() == HRESULT::from_win32(ERROR_FILE_NOT_FOUND.0) => {
            return Ok(false);
        }
        Err(error) => return Err(error),
    };
    unsafe { SetEvent(handle.0)? };
    Ok(true)
}

fn activation_name(executable: &Path) -> String {
    // The name only needs to agree between invocations of the same build.
    let path = executable
        .canonicalize()
        .unwrap_or_else(|_| executable.into());
    let mut identity = DefaultHasher::new();
    env!("CARGO_PKG_VERSION").hash(&mut identity);
    path.hash(&mut identity);
    format!("{ACTIVATE_EVENT}.{:016x}", identity.finish())
}

impl DesktopInstance {
    pub fn acquire(mode: DesktopMode, executable: &Path) -> windows::core::Result<Option<Self>> {
        let event = activation_name(executable);
        let names = DesktopNames {
            mutex: TRAY_MUTEX,
            legacy_event: ACTIVATE_EVENT,
            event: &event,
        };
        for retry in 0..=4 {
            match names.probe(mode)? {
                DesktopAttempt::Started(instance) => return Ok(Some(instance)),
                DesktopAttempt::Activated => return Ok(None),
                DesktopAttempt::Busy if mode != DesktopMode::Interactive => return Ok(None),
                DesktopAttempt::Busy => {}
            }
            if retry < 4 {
                thread::sleep(Duration::from_millis(25));
            }
        }
        wait_for_other_copy(names)
    }

    pub fn listen(
        &self,
        mut on_activate: impl FnMut() + Send + 'static,
    ) -> io::Result<ActivationListener> {
        let stop = Arc::new(Handle(unsafe {
            CreateEventW(None, true, false, PCWSTR::null())?
        }));
        let activation = Arc::clone(&self.activation);
        let legacy_activation = Arc::clone(&self.legacy_activation);
        let stop_for_thread = Arc::clone(&stop);
        let listener = thread::Builder::new()
            .name("launcher-activation".into())
            .spawn(move || {
                let handles = [stop_for_thread.0, activation.0, legacy_activation.0];
                loop {
                    match unsafe { WaitForMultipleObjects(&handles, false, INFINITE) } {
                        event
                            if event.0 == WAIT_OBJECT_0.0 + 1 || event.0 == WAIT_OBJECT_0.0 + 2 =>
                        {
                            on_activate();
                        }
                        WAIT_OBJECT_0 | WAIT_FAILED => break,
                        _ => break,
                    }
                }
            })?;
        Ok(ActivationListener {
            stop,
            listener: Some(listener),
        })
    }
}

struct CopyHandoff<'a> {
    names: DesktopNames<'a>,
    result: Option<windows::core::Result<Option<DesktopInstance>>>,
}

fn wait_for_other_copy(names: DesktopNames<'_>) -> windows::core::Result<Option<DesktopInstance>> {
    let title = wide(TITLE);
    let heading = wide("另一份启动器正在运行");
    let instruction = wide(
        "请右键点击通知区域里的旧启动器图标，选择「退出启动器」。退出后将自动打开此版本的设置。",
    );
    let mut handoff = CopyHandoff {
        names,
        result: None,
    };
    let dialog = TASKDIALOGCONFIG {
        cbSize: std::mem::size_of::<TASKDIALOGCONFIG>() as u32,
        dwFlags: TDF_CALLBACK_TIMER | TDF_ALLOW_DIALOG_CANCELLATION,
        dwCommonButtons: TDCBF_CANCEL_BUTTON,
        pszWindowTitle: PCWSTR(title.as_ptr()),
        pszMainInstruction: PCWSTR(heading.as_ptr()),
        pszContent: PCWSTR(instruction.as_ptr()),
        pfCallback: Some(poll_copy_handoff),
        lpCallbackData: (&mut handoff as *mut CopyHandoff<'_>) as isize,
        ..Default::default()
    };
    unsafe { TaskDialogIndirect(&dialog, None, None, None)? };
    handoff.result.unwrap_or(Ok(None))
}

unsafe extern "system" fn poll_copy_handoff(
    window: HWND,
    notification: TASKDIALOG_NOTIFICATIONS,
    _: WPARAM,
    _: LPARAM,
    data: isize,
) -> HRESULT {
    if notification != TDN_TIMER {
        return S_OK;
    }
    {
        // The dialog and the mutex owner stay on the same thread.
        let handoff = unsafe { &mut *(data as *mut CopyHandoff<'_>) };
        if handoff.result.is_some() {
            return S_OK;
        }
        handoff.result = Some(match handoff.names.probe(DesktopMode::Interactive) {
            Ok(DesktopAttempt::Busy) => return S_OK,
            Ok(DesktopAttempt::Activated) => Ok(None),
            Ok(DesktopAttempt::Started(instance)) => Ok(Some(instance)),
            Err(error) => Err(error),
        });
    }
    unsafe {
        SendMessageW(
            window,
            TDM_CLICK_BUTTON.0 as u32,
            Some(WPARAM(IDCANCEL.0 as usize)),
            None,
        );
    }
    S_OK
}

pub struct ActivationListener {
    stop: Arc<Handle>,
    listener: Option<JoinHandle<()>>,
}

impl Drop for ActivationListener {
    fn drop(&mut self) {
        let _ = unsafe { SetEvent(self.stop.0) };
        if let Some(listener) = self.listener.take() {
            let _ = listener.join();
        }
    }
}

pub fn settings_path() -> windows::core::Result<PathBuf> {
    unsafe {
        let folder = SHGetKnownFolderPath(&FOLDERID_LocalAppData, KF_FLAG_DEFAULT, None)?;
        let directory = PathBuf::from(OsString::from_wide(folder.as_wide()));
        CoTaskMemFree(Some(folder.0.cast()));
        Ok(directory.join("CodexProxyLauncher").join("settings.json"))
    }
}

pub fn message(text: &str, is_error: bool) {
    let title = wide(TITLE);
    let text = wide(text);
    let style = MB_OK
        | if is_error {
            MB_ICONERROR
        } else {
            MB_ICONINFORMATION
        };
    unsafe { MessageBoxW(None, PCWSTR(text.as_ptr()), PCWSTR(title.as_ptr()), style) };
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{sync::mpsc, time::Instant};

    #[test]
    fn competing_desktop_modes_only_signal_interactive_activation() {
        let mutex = format!(r"{TRAY_MUTEX}.Tests.{}", std::process::id());
        let event = format!("{mutex}.current");
        let legacy_event = format!("{mutex}.legacy");
        let names = DesktopNames {
            mutex: &mutex,
            legacy_event: &legacy_event,
            event: &event,
        };
        let DesktopAttempt::Started(instance) = names.probe(DesktopMode::Tray).unwrap() else {
            panic!("first copy did not start");
        };
        let (send, receive) = mpsc::channel();
        let listener = instance
            .listen(move || {
                let _ = send.send(());
            })
            .unwrap();
        thread::scope(|scope| {
            scope.spawn(move || {
                for mode in [DesktopMode::SignIn, DesktopMode::Tray] {
                    assert!(matches!(names.probe(mode).unwrap(), DesktopAttempt::Busy));
                }
                assert!(receive.recv_timeout(Duration::from_millis(55)).is_err());
                assert!(matches!(
                    names.probe(DesktopMode::Interactive).unwrap(),
                    DesktopAttempt::Activated
                ));
                receive.recv_timeout(Duration::from_secs(2)).unwrap();
                assert!(signal_existing(names.legacy_event).unwrap());
                receive.recv_timeout(Duration::from_secs(2)).unwrap();
            });
        });
        drop(listener);
        drop(instance);
        assert!(matches!(
            names.probe(DesktopMode::Tray).unwrap(),
            DesktopAttempt::Started(_)
        ));
    }

    #[test]
    fn an_old_or_unpublished_owner_keeps_the_lock_without_receiving_the_new_signal() {
        let mutex = format!(r"{TRAY_MUTEX}.Tests.Legacy.{}", std::process::id());
        let event = format!("{mutex}.current");
        let legacy_event = format!("{mutex}.legacy");
        let names = DesktopNames {
            mutex: &mutex,
            legacy_event: &legacy_event,
            event: &event,
        };
        let owner = MutexOwner::try_acquire(&mutex).unwrap().unwrap();
        thread::scope(|scope| {
            scope.spawn(|| {
                assert!(matches!(
                    names.probe(DesktopMode::Interactive).unwrap(),
                    DesktopAttempt::Busy
                ));
                let legacy = named_event(&legacy_event).unwrap();
                assert!(matches!(
                    names.probe(DesktopMode::Interactive).unwrap(),
                    DesktopAttempt::Busy
                ));
                assert_eq!(unsafe { WaitForSingleObject(legacy.0, 0) }, WAIT_TIMEOUT);
                assert!(!signal_existing(&event).unwrap());
            });
        });
        drop(owner);
        assert!(matches!(
            names.probe(DesktopMode::Interactive).unwrap(),
            DesktopAttempt::Started(_)
        ));
    }

    #[test]
    fn the_next_copy_can_start_after_the_owner_thread_exits_abnormally() {
        let mutex = format!(r"{TRAY_MUTEX}.Tests.Abandoned.{}", std::process::id());
        let event = format!("{mutex}.current");
        let legacy_event = format!("{mutex}.legacy");
        let names = DesktopNames {
            mutex: &mutex,
            legacy_event: &legacy_event,
            event: &event,
        };
        let wide_name = wide(&mutex);
        let handle =
            Handle(unsafe { CreateMutexW(None, false, PCWSTR(wide_name.as_ptr())) }.unwrap());
        thread::scope(|scope| {
            scope
                .spawn(|| {
                    let handle = &handle;
                    assert_eq!(unsafe { WaitForSingleObject(handle.0, 0) }, WAIT_OBJECT_0);
                })
                .join()
                .unwrap();
        });
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            match names.probe(DesktopMode::Interactive).unwrap() {
                DesktopAttempt::Started(_) => break,
                DesktopAttempt::Busy if Instant::now() < deadline => {
                    thread::sleep(Duration::from_millis(10));
                }
                _ => panic!("the copy did not take ownership of the abandoned mutex"),
            }
        }
    }
}
