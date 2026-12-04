use crate::cli::DesktopMode;
use std::{
    ffi::{OsStr, OsString},
    io,
    marker::PhantomData,
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::PathBuf,
    rc::Rc,
    sync::Arc,
    thread::{self, JoinHandle},
};
use windows::{
    Win32::{
        Foundation::{
            CloseHandle, HANDLE, WAIT_ABANDONED, WAIT_FAILED, WAIT_OBJECT_0, WAIT_TIMEOUT,
        },
        Globalization::{CSTR_EQUAL, CompareStringOrdinal},
        System::{
            Com::CoTaskMemFree,
            Threading::{
                CreateEventW, CreateMutexW, INFINITE, ReleaseMutex, SetEvent,
                WaitForMultipleObjects, WaitForSingleObject,
            },
        },
        UI::{
            Shell::{FOLDERID_LocalAppData, KF_FLAG_DEFAULT, SHGetKnownFolderPath},
            WindowsAndMessaging::{MB_ICONERROR, MB_ICONINFORMATION, MB_OK, MessageBoxW},
        },
    },
    core::PCWSTR,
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
        let name = wide(name);
        let handle = Handle(unsafe { CreateMutexW(None, false, PCWSTR(name.as_ptr()))? });
        match unsafe { WaitForSingleObject(handle.0, 0) } {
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
    _mutex: MutexOwner,
    activation: Arc<Handle>,
}

impl DesktopInstance {
    pub fn acquire(mode: DesktopMode) -> windows::core::Result<Option<Self>> {
        Self::acquire_named(mode, TRAY_MUTEX, ACTIVATE_EVENT)
    }

    fn acquire_named(
        mode: DesktopMode,
        mutex: &str,
        event: &str,
    ) -> windows::core::Result<Option<Self>> {
        let event = wide(event);
        let activation = Arc::new(Handle(unsafe {
            CreateEventW(None, false, false, PCWSTR(event.as_ptr()))?
        }));
        match MutexOwner::try_acquire(mutex)? {
            Some(owner) => Ok(Some(Self {
                _mutex: owner,
                activation,
            })),
            None => {
                if mode == DesktopMode::Interactive {
                    unsafe { SetEvent(activation.0)? };
                }
                Ok(None)
            }
        }
    }

    pub fn listen(
        &self,
        mut on_activate: impl FnMut() + Send + 'static,
    ) -> io::Result<ActivationListener> {
        let stop = Arc::new(Handle(unsafe {
            CreateEventW(None, true, false, PCWSTR::null())?
        }));
        let activation = Arc::clone(&self.activation);
        let stop_for_thread = Arc::clone(&stop);
        let listener = thread::Builder::new()
            .name("launcher-activation".into())
            .spawn(move || {
                let handles = [stop_for_thread.0, activation.0];
                loop {
                    match unsafe { WaitForMultipleObjects(&handles, false, INFINITE) } {
                        event if event.0 == WAIT_OBJECT_0.0 + 1 => on_activate(),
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
    use std::{sync::mpsc, time::Duration};

    #[test]
    fn competing_desktop_modes_only_signal_interactive_activation() {
        let mutex = format!(r"{TRAY_MUTEX}.Tests.{}", std::process::id());
        let event = format!(r"{ACTIVATE_EVENT}.Tests.{}", std::process::id());
        let instance = DesktopInstance::acquire_named(DesktopMode::Tray, &mutex, &event)
            .unwrap()
            .unwrap();
        let (send, receive) = mpsc::channel();
        let listener = instance
            .listen(move || {
                let _ = send.send(());
            })
            .unwrap();
        for mode in [
            DesktopMode::SignIn,
            DesktopMode::Tray,
            DesktopMode::Interactive,
        ] {
            let mutex = mutex.clone();
            let event = event.clone();
            thread::spawn(move || {
                assert!(
                    DesktopInstance::acquire_named(mode, &mutex, &event)
                        .unwrap()
                        .is_none()
                );
            })
            .join()
            .unwrap();
            if mode == DesktopMode::Interactive {
                receive.recv_timeout(Duration::from_secs(2)).unwrap();
            } else {
                assert!(receive.recv_timeout(Duration::from_millis(55)).is_err());
            }
        }
        drop(listener);
        drop(instance);
        assert!(
            DesktopInstance::acquire_named(DesktopMode::Tray, &mutex, &event)
                .unwrap()
                .is_some()
        );
    }
}
