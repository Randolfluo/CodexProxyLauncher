use std::sync::Mutex;
use tauri::{
    AppHandle, LogicalSize, Manager, PhysicalPosition, PhysicalSize, WebviewUrl, WebviewWindow,
    WebviewWindowBuilder,
};

pub const LABEL: &str = "tray";
const WIDTH: f64 = 264.0;
const GAP: f64 = 6.0;

#[derive(Default)]
struct Layout {
    anchor: Option<PhysicalPosition<f64>>,
    height: Option<f64>,
}

#[derive(Default)]
pub struct Popup(Mutex<Layout>);

impl Popup {
    pub fn open(&self, app: &AppHandle, anchor: PhysicalPosition<f64>) -> tauri::Result<()> {
        if let Some(window) = app.get_webview_window(LABEL) {
            self.0.lock().unwrap().anchor = Some(anchor);
            return self.present(&window);
        }
        *self.0.lock().unwrap() = Layout {
            anchor: Some(anchor),
            height: None,
        };
        WebviewWindowBuilder::new(app, LABEL, WebviewUrl::default())
            .title("Codex Proxy Launcher · 托盘菜单")
            .inner_size(WIDTH, 130.0)
            .visible(false)
            .focused(false)
            .resizable(false)
            .decorations(false)
            .transparent(true)
            .always_on_top(true)
            .skip_taskbar(true)
            .zoom_hotkeys_enabled(false)
            .build()?;
        Ok(())
    }

    pub fn resized(&self, window: &WebviewWindow, height: f64) -> tauri::Result<()> {
        self.0.lock().unwrap().height = Some(height);
        self.present(window)
    }

    pub fn dismiss(&self, app: &AppHandle) {
        self.0.lock().unwrap().anchor = None;
        if let Some(window) = app.get_webview_window(LABEL) {
            let _ = window.hide();
        }
    }

    fn present(&self, window: &WebviewWindow) -> tauri::Result<()> {
        let geometry = {
            let layout = self.0.lock().unwrap();
            layout.anchor.zip(layout.height)
        };
        let Some((anchor, height)) = geometry else {
            return Ok(());
        };
        let position = anchor.cast::<i32>();
        let requested = LogicalSize::new(WIDTH, height);
        if let Some(monitor) = window.monitor_from_point(anchor.x, anchor.y)? {
            let scale = monitor.scale_factor();
            let work = monitor.work_area();
            let (position, size) = place(
                position,
                work.position,
                work.size,
                requested.to_physical(scale),
                (GAP * scale).round() as i32,
            );
            window.set_position(position)?;
            window.set_size(size)?;
        } else {
            window.set_position(position)?;
            window.set_size(requested)?;
        }
        if !window.is_visible()? {
            window.show()?;
            // On Windows, showing the hidden window can register a taskbar tab again.
            window.set_skip_taskbar(true)?;
            window.set_focus()?;
        }
        Ok(())
    }
}

fn place(
    anchor: PhysicalPosition<i32>,
    origin: PhysicalPosition<i32>,
    work: PhysicalSize<u32>,
    requested: PhysicalSize<u32>,
    gap: i32,
) -> (PhysicalPosition<i32>, PhysicalSize<u32>) {
    let size = PhysicalSize::new(
        requested.width.min(work.width),
        requested.height.min(work.height),
    );
    let (left, top) = (origin.x, origin.y);
    let (right, bottom) = (left + work.width as i32, top + work.height as i32);
    let (width, height) = (size.width as i32, size.height as i32);
    let x = anchor.x.clamp(left, right);
    let y = anchor.y.clamp(top, bottom);
    let x = if x - width >= left {
        x - width
    } else {
        x + gap
    };
    let y = if y + gap + height <= bottom {
        y + gap
    } else {
        y - gap - height
    };
    (
        PhysicalPosition::new(x.clamp(left, right - width), y.clamp(top, bottom - height)),
        size,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opens_above_the_bottom_taskbar_and_below_the_top_taskbar() {
        let size = PhysicalSize::new(264, 134);
        let work = PhysicalSize::new(1920, 1040);
        let (bottom, _) = place(
            PhysicalPosition::new(1870, 1067),
            PhysicalPosition::new(0, 0),
            work,
            size,
            6,
        );
        let (top, _) = place(
            PhysicalPosition::new(1870, 20),
            PhysicalPosition::new(0, 40),
            work,
            size,
            6,
        );
        assert_eq!(bottom, PhysicalPosition::new(1606, 900));
        assert_eq!(top, PhysicalPosition::new(1606, 46));
    }

    #[test]
    fn uses_the_secondary_monitor_work_area_at_200_percent() {
        let requested = LogicalSize::new(264.0, 134.0).to_physical(2.0);
        let (position, size) = place(
            PhysicalPosition::new(-1910, 978),
            PhysicalPosition::new(-1920, -100),
            PhysicalSize::new(1920, 1040),
            requested,
            12,
        );
        assert_eq!(position, PhysicalPosition::new(-1898, 660));
        assert_eq!(size, PhysicalSize::new(528, 268));
    }

    #[test]
    fn a_small_work_area_keeps_the_popup_on_screen() {
        let origin = PhysicalPosition::new(100, -20);
        let work = PhysicalSize::new(120, 100);
        let (position, size) = place(origin, origin, work, PhysicalSize::new(264, 134), 6);
        assert_eq!(position, origin);
        assert_eq!(size, work);
    }
}
