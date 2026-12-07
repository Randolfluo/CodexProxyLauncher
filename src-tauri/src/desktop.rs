use crate::{
    cli::DesktopMode,
    launch::{self, Outcome},
    proxy_check::{self, ResultStatus, Status, Tone},
    settings::{Appearance, Draft, Proxy, Settings, Store, Validation},
    startup::{Registration, StartupStatus},
    tray_popup::{self, Popup},
    win::{self, DesktopInstance},
};
use serde::{Deserialize, Serialize};
use std::{
    sync::Mutex,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tauri::{
    AppHandle, Emitter, LogicalPosition, LogicalSize, Manager, RunEvent, WebviewWindow,
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
};

const WINDOW: &str = "main";
const UPDATE_EVENT: &str = "launcher-update";
const TRAY_UPDATE_EVENT: &str = "tray-update";
const CLEANUP_TEXT: &str = "结束当前会话中的 Codex 进程，之后可手动打开。";
const DEFAULT_SIZE: (f64, f64) = (680., 720.);
const MINIMUM_SIZE: (f64, f64) = (320., 256.);

pub fn run(mode: DesktopMode, instance: &DesktopInstance) -> tauri::Result<()> {
    let app = tauri::Builder::default()
        .setup(move |app| {
            let store = Store::new(win::settings_path()?);
            let registration = Registration::for_current_user()?;
            let startup = registration.status(mode == DesktopMode::Interactive);
            let (saved, warning) = store.load();
            let open_at_start = mode.open_at_start(saved.start_silently);
            let launch_at_start = mode.launch_at_start(saved.launch_codex_on_startup);
            app.manage(Desktop {
                store,
                registration,
                model: Mutex::new(Model::new(saved, startup, warning)),
            });
            app.manage(Popup::default());
            install_tray(app.handle())?;
            if open_at_start {
                show_settings(app.handle())?;
            }
            if launch_at_start {
                start_launch(app.handle(), false);
            }
            Ok(())
        })
        .on_window_event(|window, event| match (window.label(), event) {
            (WINDOW, tauri::WindowEvent::CloseRequested { api, .. }) => {
                api.prevent_close();
                close_settings(window.app_handle());
            }
            (tray_popup::LABEL, tauri::WindowEvent::CloseRequested { api, .. }) => {
                api.prevent_close();
                window.state::<Popup>().dismiss(window.app_handle());
            }
            (tray_popup::LABEL, tauri::WindowEvent::Focused(false))
                if window.is_visible().unwrap_or(false) =>
            {
                window.state::<Popup>().dismiss(window.app_handle());
            }
            _ => {}
        })
        .invoke_handler(tauri::generate_handler![
            snapshot,
            edit_settings,
            change_startup,
            switch_startup,
            launch_codex,
            request_cleanup,
            confirm_cleanup,
            check_proxy,
            window_action,
            set_window_size,
            tray_snapshot,
            tray_ready,
            tray_action,
        ])
        .build(tauri::generate_context!())?;
    let handle = app.handle().clone();
    let mut listener = Some(
        instance
            .listen(move || {
                let app = handle.clone();
                let _ = handle.run_on_main_thread(move || open_settings(&app));
            })
            .map_err(tauri::Error::Io)?,
    );
    app.run(move |app, event| {
        if matches!(event, RunEvent::Exit) {
            drop(listener.take());
            if let Some(desktop) = app.try_state::<Desktop>() {
                desktop.flush();
            }
        }
    });
    Ok(())
}

struct Desktop {
    store: Store,
    registration: Registration,
    model: Mutex<Model>,
}

impl Desktop {
    fn flush(&self) {
        self.model.lock().unwrap().save(&self.store);
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
enum Operation {
    #[default]
    Idle,
    Launching,
    Confirming,
    Cleaning,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct Snapshot {
    revision: u64,
    version: &'static str,
    draft: Draft,
    validation: Validation,
    startup: StartupStatus,
    settings_warning: Option<String>,
    save: Status,
    probe: ResultStatus,
    probing: bool,
    launch: Status,
    launch_at: Option<u64>,
    cleanup: Status,
    operation: Operation,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct TraySnapshot {
    revision: u64,
    appearance: Appearance,
    endpoint: Option<String>,
    launching: bool,
    can_launch: bool,
    can_exit: bool,
}

struct Model {
    data: Snapshot,
    saved: Settings,
    proxy: Option<Proxy>,
    draft_generation: u64,
    probe_generation: u64,
    probe_task: Option<tauri::async_runtime::JoinHandle<()>>,
    exit_requested: bool,
}

impl Model {
    fn new(saved: Settings, startup: StartupStatus, warning: Option<String>) -> Self {
        let draft = Draft::from(&saved);
        let proxy = draft.proxy().ok();
        Self {
            data: Snapshot {
                revision: 0,
                version: env!("CARGO_PKG_VERSION"),
                draft,
                validation: Validation::default(),
                startup,
                settings_warning: warning,
                save: Status::new("更改将自动保存", Tone::Neutral),
                probe: ResultStatus::idle(),
                probing: false,
                launch: Status::new("尚未启动", Tone::Neutral),
                launch_at: None,
                cleanup: Status::new(CLEANUP_TEXT, Tone::Neutral),
                operation: Operation::Idle,
            },
            saved,
            proxy,
            draft_generation: 0,
            probe_generation: 0,
            probe_task: None,
            exit_requested: false,
        }
    }

    fn touch(&mut self) {
        self.data.revision += 1;
    }

    fn edit(&mut self, draft: Draft) -> u64 {
        let proxy = draft.proxy();
        let next_proxy = proxy.as_ref().ok();
        if self.proxy.as_ref() != next_proxy {
            self.probe_generation += 1;
            if let Some(task) = self.probe_task.take() {
                task.abort();
            }
            self.data.probing = false;
            self.data.probe = ResultStatus::idle();
        }
        self.data.validation = proxy.as_ref().err().copied().unwrap_or_default();
        self.proxy = proxy.ok();
        self.data.draft = draft;
        self.draft_generation += 1;
        self.data.save = if self.proxy.is_none() {
            Status::new("待修正", Tone::Warning)
        } else if self.data.draft.settings_to_save(&self.saved) != self.saved {
            Status::new("正在保存…", Tone::Working)
        } else {
            Status::new("更改将自动保存", Tone::Neutral)
        };
        self.touch();
        self.draft_generation
    }

    fn save(&mut self, store: &Store) {
        let next = self.data.draft.settings_to_save(&self.saved);
        if next == self.saved {
            return;
        }
        match store.save(&next) {
            Ok(()) => {
                self.saved = next;
                self.data.settings_warning = None;
                if self.proxy.is_some() {
                    self.data.save = Status::new("已保存", Tone::Success);
                }
            }
            Err(error) => {
                self.data.save = Status::new("保存失败", Tone::Error);
                self.data.settings_warning = Some(format!(
                    "无法保存本地设置，请检查配置目录的写入权限。\n{error}"
                ));
            }
        }
        self.touch();
    }

    fn can_launch(&self) -> bool {
        !self.exit_requested && self.data.operation == Operation::Idle && self.proxy.is_some()
    }

    fn can_exit_from_tray(&self) -> bool {
        !self.exit_requested
            && !matches!(
                self.data.operation,
                Operation::Confirming | Operation::Cleaning
            )
    }

    fn tray_snapshot(&self) -> TraySnapshot {
        TraySnapshot {
            revision: self.data.revision,
            appearance: self.data.draft.appearance,
            endpoint: self.proxy.as_ref().map(Proxy::authority),
            launching: self.data.operation == Operation::Launching,
            can_launch: self.can_launch(),
            can_exit: self.can_exit_from_tray(),
        }
    }
}

fn install_tray(app: &AppHandle) -> tauri::Result<()> {
    let icon = app
        .default_window_icon()
        .cloned()
        .ok_or_else(|| tauri::Error::AssetNotFound("App.ico".into()))?;
    TrayIconBuilder::with_id("launcher")
        .icon(icon)
        .tooltip(win::TITLE)
        .on_tray_icon_event(|tray, event| {
            let TrayIconEvent::Click {
                button,
                button_state: MouseButtonState::Up,
                position,
                ..
            } = event
            else {
                return;
            };
            let app = tray.app_handle().clone();
            let _ = tray.app_handle().run_on_main_thread(move || match button {
                MouseButton::Left => open_settings(&app),
                MouseButton::Right => {
                    if let Err(error) = app.state::<Popup>().open(&app, position) {
                        win::message(&format!("无法打开托盘菜单。\n{error}"), true);
                    }
                }
                _ => {}
            });
        })
        .build(app)?;
    publish(app);
    Ok(())
}

fn publish(app: &AppHandle) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        let Some(desktop) = handle.try_state::<Desktop>() else {
            return;
        };
        let (data, tray) = {
            let model = desktop.model.lock().unwrap();
            let tray = handle
                .get_webview_window(tray_popup::LABEL)
                .map(|_| model.tray_snapshot());
            (model.data.clone(), tray)
        };
        if let Some(tray) = tray {
            let _ = handle.emit(TRAY_UPDATE_EVENT, tray);
        }
        let _ = handle.emit(UPDATE_EVENT, data);
    });
}

fn open_settings(app: &AppHandle) {
    app.state::<Popup>().dismiss(app);
    let status = app.state::<Desktop>().registration.status(false);
    update_startup(app, status);
    if let Err(error) = show_settings(app) {
        win::message(&format!("无法打开设置窗口。\n{error}"), true);
    }
}

fn show_settings(app: &AppHandle) -> tauri::Result<()> {
    let window = match app.get_webview_window(WINDOW) {
        Some(window) => window,
        None => {
            let window =
                tauri::WebviewWindowBuilder::from_config(app, &app.config().app.windows[0])?
                    .build()?;
            resize_to(
                &window,
                LogicalSize::new(DEFAULT_SIZE.0, DEFAULT_SIZE.1),
                true,
            )?;
            window
        }
    };
    window.unminimize()?;
    window.show()?;
    window.set_focus()
}

fn close_settings(app: &AppHandle) {
    let desktop = app.state::<Desktop>();
    let close_to_tray = {
        let mut model = desktop.model.lock().unwrap();
        if model.data.operation == Operation::Confirming {
            model.data.operation = Operation::Idle;
            model.touch();
        }
        model.save(&desktop.store);
        model.data.draft.close_to_tray
    };
    if close_to_tray {
        if let Some(window) = app.get_webview_window(WINDOW) {
            let _ = window.hide();
        }
        publish(app);
    } else {
        request_exit(app);
    }
}

fn request_exit(app: &AppHandle) {
    let desktop = app.state::<Desktop>();
    let exit_now = {
        let mut model = desktop.model.lock().unwrap();
        model.save(&desktop.store);
        model.exit_requested = true;
        model.touch();
        model.data.operation == Operation::Idle
    };
    if exit_now {
        app.exit(0);
        return;
    }
    if let Some(window) = app.get_webview_window(WINDOW) {
        let _ = window.hide();
    }
    publish(app);
}

#[tauri::command]
fn snapshot(app: AppHandle) -> Snapshot {
    app.state::<Desktop>().model.lock().unwrap().data.clone()
}

#[tauri::command]
fn tray_snapshot(app: AppHandle) -> TraySnapshot {
    app.state::<Desktop>().model.lock().unwrap().tray_snapshot()
}

#[tauri::command]
fn tray_ready(window: WebviewWindow, height: f64) -> Result<(), String> {
    if window.label() != tray_popup::LABEL || !(1.0..=512.0).contains(&height) {
        return Err("无效的托盘菜单大小。".into());
    }
    window
        .state::<Popup>()
        .resized(&window, height)
        .map_err(|error| error.to_string())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
enum TrayAction {
    Launch,
    Settings,
    Exit,
    Dismiss,
}

#[tauri::command]
async fn tray_action(window: WebviewWindow, action: TrayAction) -> Result<(), String> {
    if window.label() != tray_popup::LABEL {
        return Err("托盘菜单操作需要从托盘发起。".into());
    }
    let app = window.app_handle().clone();
    let handle = app.clone();
    app.run_on_main_thread(move || match action {
        TrayAction::Settings => open_settings(&handle),
        TrayAction::Launch => {
            handle.state::<Popup>().dismiss(&handle);
            start_launch(&handle, true);
        }
        TrayAction::Exit => {
            let can_exit = handle
                .state::<Desktop>()
                .model
                .lock()
                .unwrap()
                .can_exit_from_tray();
            if can_exit {
                handle.state::<Popup>().dismiss(&handle);
                request_exit(&handle);
            }
        }
        TrayAction::Dismiss => handle.state::<Popup>().dismiss(&handle),
    })
    .map_err(|error| error.to_string())
}

#[tauri::command]
fn edit_settings(app: AppHandle, draft: Draft) {
    let generation = app.state::<Desktop>().model.lock().unwrap().edit(draft);
    publish(&app);
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_millis(500)).await;
        let desktop = app.state::<Desktop>();
        {
            let mut model = desktop.model.lock().unwrap();
            if model.draft_generation != generation {
                return;
            }
            model.save(&desktop.store);
        }
        publish(&app);
    });
}

#[tauri::command]
fn change_startup(app: AppHandle, enabled: bool) -> Snapshot {
    let status = app.state::<Desktop>().registration.change(enabled);
    update_startup(&app, status)
}

#[tauri::command]
fn switch_startup(app: AppHandle, expected_path: String) -> Snapshot {
    let status = app
        .state::<Desktop>()
        .registration
        .switch(std::path::Path::new(&expected_path));
    update_startup(&app, status)
}

fn update_startup(app: &AppHandle, status: StartupStatus) -> Snapshot {
    let desktop = app.state::<Desktop>();
    let snapshot = {
        let mut model = desktop.model.lock().unwrap();
        if model.data.startup == status {
            return model.data.clone();
        }
        model.data.startup = status;
        model.touch();
        model.data.clone()
    };
    publish(app);
    snapshot
}

#[tauri::command]
fn launch_codex(app: AppHandle) {
    start_launch(&app, true);
}

fn start_launch(app: &AppHandle, reveal_failure: bool) {
    let desktop = app.state::<Desktop>();
    let operation = {
        let mut model = desktop.model.lock().unwrap();
        if !model.can_launch() {
            return;
        }
        model.save(&desktop.store);
        let proxy = model.proxy.as_ref().unwrap().address();
        let restart = model.data.draft.restart_running;
        model.data.operation = Operation::Launching;
        model.data.launch_at = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .ok()
            .map(|time| time.as_millis() as u64);
        model.data.launch = Status::new("正在启动…", Tone::Working);
        model.touch();
        launch::Operation::Launch {
            proxy,
            app_id: String::new(),
            restart,
        }
    };
    do_operation(app, operation, reveal_failure);
}

#[tauri::command]
fn request_cleanup(app: AppHandle) -> bool {
    let desktop = app.state::<Desktop>();
    {
        let mut model = desktop.model.lock().unwrap();
        if model.data.operation != Operation::Idle || model.exit_requested {
            return false;
        }
        model.data.operation = Operation::Confirming;
        model.touch();
    }
    publish(&app);
    true
}

#[tauri::command]
fn confirm_cleanup(app: AppHandle, confirmed: bool) {
    let desktop = app.state::<Desktop>();
    {
        let mut model = desktop.model.lock().unwrap();
        if model.data.operation != Operation::Confirming || model.exit_requested {
            return;
        }
        model.data.operation = if confirmed {
            Operation::Cleaning
        } else {
            Operation::Idle
        };
        if confirmed {
            model.data.cleanup = Status::new("正在等待 Codex 进程退出…", Tone::Working);
        }
        model.touch();
    }
    if confirmed {
        do_operation(&app, launch::Operation::Cleanup, false);
    } else {
        publish(&app);
    }
}

fn do_operation(app: &AppHandle, operation: launch::Operation, reveal_failure: bool) {
    publish(app);
    let handle = app.clone();
    let is_cleanup = matches!(operation, launch::Operation::Cleanup);
    tauri::async_runtime::spawn(async move {
        let result = tauri::async_runtime::spawn_blocking(move || launch::execute(operation))
            .await
            .unwrap_or_else(|error| Err(error.to_string()));
        let (succeeded, exit) = {
            let desktop = handle.state::<Desktop>();
            let mut model = desktop.model.lock().unwrap();
            let succeeded = model.finish(result, is_cleanup);
            (succeeded, model.exit_requested)
        };
        if exit {
            handle.exit(0);
            return;
        }
        if reveal_failure && !succeeded {
            let app = handle.clone();
            let _ = handle.run_on_main_thread(move || open_settings(&app));
        }
        publish(&handle);
    });
}

impl Model {
    fn finish(&mut self, result: Result<Outcome, String>, is_cleanup: bool) -> bool {
        let succeeded = match result {
            Ok(Outcome::Started { .. }) => {
                self.data.launch = Status::new("Windows 已接受启动请求", Tone::Success);
                self.data.cleanup = Status::new(CLEANUP_TEXT, Tone::Neutral);
                true
            }
            Ok(Outcome::AlreadyRunning) => {
                self.data.launch = Status::new("Codex 已在运行，请退出旧实例后重试", Tone::Warning);
                false
            }
            Ok(Outcome::Cleaned) => {
                self.data.cleanup = Status::new("清理完成，Codex 已退出。", Tone::Success);
                true
            }
            Ok(Outcome::NoneToClean) => {
                self.data.cleanup = Status::new("当前没有需要清理的 Codex 进程。", Tone::Neutral);
                true
            }
            Ok(Outcome::Busy) => {
                let status = Status::new("已有启动或清理请求，请稍后重试", Tone::Warning);
                if is_cleanup {
                    self.data.cleanup = status
                } else {
                    self.data.launch = status
                }
                false
            }
            Err(error) => {
                if is_cleanup {
                    self.data.cleanup = Status::failure("清理失败", error);
                } else {
                    self.data.launch = Status::failure("启动失败", error);
                }
                false
            }
        };
        self.data.operation = Operation::Idle;
        self.touch();
        succeeded
    }
}

#[tauri::command]
fn check_proxy(app: AppHandle) {
    let desktop = app.state::<Desktop>();
    {
        let mut model = desktop.model.lock().unwrap();
        let Some(proxy) = model.proxy.clone() else {
            return;
        };
        if model.data.probing {
            return;
        }
        model.probe_generation += 1;
        let generation = model.probe_generation;
        model.data.probing = true;
        model.data.probe = ResultStatus::checking();
        model.touch();
        let handle = app.clone();
        model.probe_task = Some(tauri::async_runtime::spawn(async move {
            let result = proxy_check::check(proxy).await;
            {
                let desktop = handle.state::<Desktop>();
                let mut model = desktop.model.lock().unwrap();
                if generation != model.probe_generation {
                    return;
                }
                model.probe_task = None;
                model.data.probing = false;
                model.data.probe = result;
                model.touch();
            }
            publish(&handle);
        }));
    }
    publish(&app);
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
enum WindowAction {
    Close,
    Minimize,
    Maximize,
    ResetSize,
    ResizeLeft,
    ResizeRight,
    ResizeUp,
    ResizeDown,
}

#[tauri::command]
fn window_action(
    window: WebviewWindow,
    action: WindowAction,
    large_step: bool,
) -> Result<(), String> {
    let result = match action {
        WindowAction::Close => window.close(),
        WindowAction::Minimize => window.minimize(),
        WindowAction::Maximize => {
            if window.is_maximized().map_err(|error| error.to_string())? {
                window.unmaximize()
            } else {
                window.maximize()
            }
        }
        WindowAction::ResetSize => resize_to(
            &window,
            LogicalSize::new(DEFAULT_SIZE.0, DEFAULT_SIZE.1),
            true,
        ),
        _ => {
            let size = window.inner_size().map_err(|error| error.to_string())?;
            let scale = window.scale_factor().map_err(|error| error.to_string())?;
            let mut logical = size.to_logical::<f64>(scale);
            let step = if large_step { 64. } else { 16. };
            match action {
                WindowAction::ResizeLeft => logical.width -= step,
                WindowAction::ResizeRight => logical.width += step,
                WindowAction::ResizeUp => logical.height -= step,
                WindowAction::ResizeDown => logical.height += step,
                _ => unreachable!(),
            }
            resize_to(&window, logical, false)
        }
    };
    result.map_err(|error| error.to_string())
}

#[tauri::command]
fn set_window_size(window: WebviewWindow, width: f64, height: f64) -> Result<(), String> {
    if !width.is_finite() || !height.is_finite() {
        return Err("无效的窗口大小。".into());
    }
    resize_to(&window, LogicalSize::new(width, height), false).map_err(|error| error.to_string())
}

fn resize_to(
    window: &WebviewWindow,
    requested: LogicalSize<f64>,
    reposition: bool,
) -> tauri::Result<()> {
    if window.is_maximized()? {
        return Ok(());
    }
    let mut width = requested.width.max(MINIMUM_SIZE.0);
    let mut height = requested.height.max(MINIMUM_SIZE.1);
    if let Some(monitor) = window.current_monitor()? {
        let scale = window.scale_factor()?;
        let area = monitor.work_area();
        let origin = area.position.to_logical::<f64>(scale);
        let limits = area.size.to_logical::<f64>(scale);
        let position = window.outer_position()?.to_logical::<f64>(scale);
        let x = position.x.max(origin.x);
        let y = position.y.max(origin.y);
        let max_width = if reposition {
            limits.width
        } else {
            origin.x + limits.width - x
        };
        let max_height = if reposition {
            limits.height
        } else {
            origin.y + limits.height - y
        };
        width = width.min(max_width.max(MINIMUM_SIZE.0));
        height = height.min(max_height.max(MINIMUM_SIZE.1));
        if reposition {
            window.set_position(LogicalPosition::new(
                x.min((origin.x + limits.width - width).max(origin.x)),
                y.min((origin.y + limits.height - height).max(origin.y)),
            ))?;
        }
    }
    window.set_size(LogicalSize::new(width, height))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tray_reflects_the_current_theme_endpoint_and_available_actions() {
        let mut model = Model::new(Settings::default(), StartupStatus::default(), None);
        let mut draft = model.data.draft.clone();
        draft.appearance = Appearance::Dark;
        draft.host = "2001:db8::1".into();
        draft.port = "8042".into();
        model.edit(draft.clone());
        let idle = model.tray_snapshot();
        assert_eq!(idle.appearance, Appearance::Dark);
        assert_eq!(idle.endpoint.as_deref(), Some("[2001:db8::1]:8042"));
        assert!(idle.can_launch && idle.can_exit);

        model.data.operation = Operation::Launching;
        let launching = model.tray_snapshot();
        assert!(launching.launching && !launching.can_launch && launching.can_exit);

        model.data.operation = Operation::Confirming;
        let confirming = model.tray_snapshot();
        assert!(!confirming.can_launch && !confirming.can_exit);

        model.data.operation = Operation::Idle;
        draft.port = "invalid".into();
        model.edit(draft);
        let invalid = model.tray_snapshot();
        assert!(invalid.revision > idle.revision);
        assert!(invalid.endpoint.is_none() && !invalid.can_launch && invalid.can_exit);
    }

    #[test]
    fn cleanup_result_leaves_previous_launch_feedback_and_time_intact() {
        let mut model = Model::new(Settings::default(), StartupStatus::default(), None);
        model.data.launch_at = Some(42);
        assert!(model.finish(
            Ok(Outcome::Started {
                app_id: "Fixture!App".into(),
                pid: 1
            }),
            false
        ));
        for (result, expected) in [
            (Ok(Outcome::Cleaned), "清理完成，Codex 已退出。"),
            (Ok(Outcome::NoneToClean), "当前没有需要清理的 Codex 进程。"),
            (Ok(Outcome::Busy), "已有启动或清理请求，请稍后重试"),
            (Err("fixture error".into()), "清理失败"),
        ] {
            model.data.operation = Operation::Cleaning;
            assert!(!model.can_launch());
            model.finish(result, true);
            assert_eq!(model.data.cleanup.text, expected);
            assert_eq!(model.data.launch.text, "Windows 已接受启动请求");
            assert_eq!(model.data.launch_at, Some(42));
            assert!(model.can_launch());
        }
    }

    #[test]
    fn an_invalid_new_endpoint_cancels_late_probe_results_and_blocks_launch() {
        let mut model = Model::new(Settings::default(), StartupStatus::default(), None);
        model.data.probing = true;
        let generation = model.probe_generation;
        let mut draft = model.data.draft.clone();
        draft.port = "invalid".into();
        model.edit(draft);
        assert!(!model.data.probing);
        assert!(model.probe_generation > generation);
        assert!(!model.can_launch());
        assert!(model.data.validation.port);
    }
}
