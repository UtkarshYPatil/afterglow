//! Click-through windows, one per monitor.

use std::{
    mem::size_of,
    sync::{
        Once,
        atomic::{AtomicBool, Ordering},
    },
};

use windows::{
    Win32::{
        Foundation::{COLORREF, HANDLE, HWND, LPARAM, LRESULT, RECT, WPARAM},
        Graphics::Gdi::{
            DEVMODEW, ENUM_CURRENT_SETTINGS, EnumDisplayMonitors, EnumDisplaySettingsW,
            GetMonitorInfoW, HDC, HMONITOR, MONITOR_DEFAULTTONULL, MONITORINFOEXW,
            MonitorFromWindow,
        },
        System::{
            LibraryLoader::GetModuleHandleW,
            RemoteDesktop::{NOTIFY_FOR_THIS_SESSION, WTSRegisterSessionNotification},
        },
        UI::{
            HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI},
            Shell::{
                QUNS_BUSY, QUNS_PRESENTATION_MODE, QUNS_RUNNING_D3D_FULL_SCREEN,
                SHQueryUserNotificationState,
            },
            WindowsAndMessaging::*,
        },
    },
    core::{BOOL, PCWSTR, Result, w},
};

const CLASS_NAME: PCWSTR = w!("AfterglowOverlay");
const DEFAULT_DPI: f32 = 96.0;

static LOCKED: AtomicBool = AtomicBool::new(false);
static DISPLAYS_CHANGED: AtomicBool = AtomicBool::new(false);

/// Whether the Windows session is locked.
pub fn is_locked() -> bool {
    LOCKED.load(Ordering::Relaxed)
}

/// Whether Windows reported a display change since the last call. It may turn out to be no change.
pub fn take_displays_changed() -> bool {
    DISPLAYS_CHANGED.swap(false, Ordering::Relaxed)
}

#[derive(PartialEq)]
pub struct Monitor {
    pub handle: HMONITOR,
    pub bounds: RECT,
    /// Display scaling, 1.0 for 100%.
    pub scale: f32,
    pub refresh_hz: u32,
}

pub fn monitors() -> Vec<Monitor> {
    let mut handles: Vec<HMONITOR> = Vec::new();
    // SAFETY: the callback runs only during this call, while `handles` is alive.
    unsafe {
        let _ = EnumDisplayMonitors(None, None, Some(collect), LPARAM(&raw mut handles as isize));
    }
    handles.into_iter().filter_map(describe).collect()
}

unsafe extern "system" fn collect(monitor: HMONITOR, _: HDC, _: *mut RECT, list: LPARAM) -> BOOL {
    unsafe { (*(list.0 as *mut Vec<HMONITOR>)).push(monitor) };
    true.into()
}

/// None if the monitor was unplugged since it was listed.
fn describe(handle: HMONITOR) -> Option<Monitor> {
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    let mut mode = DEVMODEW {
        dmSize: size_of::<DEVMODEW>() as u16,
        ..Default::default()
    };
    let (mut dpi, mut dpi_y) = (0, 0);
    unsafe {
        GetMonitorInfoW(handle, (&raw mut info).cast()).ok().ok()?;
        GetDpiForMonitor(handle, MDT_EFFECTIVE_DPI, &mut dpi, &mut dpi_y).ok()?;
        EnumDisplaySettingsW(
            PCWSTR(info.szDevice.as_ptr()),
            ENUM_CURRENT_SETTINGS,
            &mut mode,
        )
        .ok()
        .ok()?;
    }
    Some(Monitor {
        handle,
        bounds: info.monitorInfo.rcMonitor,
        scale: dpi as f32 / DEFAULT_DPI,
        refresh_hz: mode.dmDisplayFrequency,
    })
}

/// The monitor covered by a full-screen game, video or slideshow, if any.
pub fn full_screen_monitor() -> Option<HMONITOR> {
    let state = unsafe { SHQueryUserNotificationState() }.ok()?;
    if ![
        QUNS_BUSY,
        QUNS_RUNNING_D3D_FULL_SCREEN,
        QUNS_PRESENTATION_MODE,
    ]
    .contains(&state)
    {
        return None;
    }
    let monitor = unsafe { MonitorFromWindow(GetForegroundWindow(), MONITOR_DEFAULTTONULL) };
    (!monitor.is_invalid()).then_some(monitor)
}

/// Covers one monitor, passes every click through, and never takes focus.
pub struct Window(pub HWND);

impl Window {
    pub fn new(bounds: RECT) -> Result<Self> {
        Self::create(w!("Afterglow overlay"), bounds)
    }

    /// A window that is never shown. It hears about locking and display changes while the
    /// visible ones are being rebuilt, or when there is no monitor to put one on.
    pub fn listener() -> Result<Self> {
        let window = Self::create(w!("Afterglow listener"), RECT::default())?;
        unsafe { WTSRegisterSessionNotification(window.0, NOTIFY_FOR_THIS_SESSION)? };
        Ok(window)
    }

    fn create(title: PCWSTR, bounds: RECT) -> Result<Self> {
        static REGISTER: Once = Once::new();
        unsafe {
            let instance = GetModuleHandleW(None)?.into();
            REGISTER.call_once(|| {
                let class = WNDCLASSW {
                    lpfnWndProc: Some(on_message),
                    hInstance: instance,
                    lpszClassName: CLASS_NAME,
                    ..Default::default()
                };
                // A failure here shows up as an error from CreateWindowExW below.
                RegisterClassW(&class);
            });
            let hwnd = CreateWindowExW(
                WS_EX_LAYERED
                    | WS_EX_TRANSPARENT
                    | WS_EX_NOACTIVATE
                    | WS_EX_TOOLWINDOW
                    | WS_EX_TOPMOST
                    | WS_EX_NOREDIRECTIONBITMAP,
                CLASS_NAME,
                title,
                WS_POPUP,
                bounds.left,
                bounds.top,
                bounds.right - bounds.left,
                bounds.bottom - bounds.top,
                None,
                None,
                Some(instance),
                None,
            )?;
            let window = Self(hwnd);
            // Layered windows stay invisible until their opacity is set.
            SetLayeredWindowAttributes(hwnd, COLORREF(0), 255, LWA_ALPHA)?;
            // Stops Windows from treating us as a full-screen app and silencing notifications.
            SetPropW(hwnd, w!("NonRudeHWND"), Some(HANDLE(1 as _)))?;
            Ok(window)
        }
    }

    /// Shows the window above all others, including the taskbar, without focusing it.
    pub fn raise(&self) {
        let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW;
        // Fails only if the window is gone, which the next frame reports.
        let _ = unsafe { SetWindowPos(self.0, Some(HWND_TOPMOST), 0, 0, 0, 0, flags) };
    }

    pub fn hide(&self) {
        let _ = unsafe { ShowWindow(self.0, SW_HIDE) };
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        let _ = unsafe { DestroyWindow(self.0) };
    }
}

/// Handles everything Windows has queued for this thread's windows.
pub fn pump_messages() {
    let mut message = MSG::default();
    unsafe {
        while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
            DispatchMessageW(&message);
        }
    }
}

unsafe extern "system" fn on_message(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_WTSSESSION_CHANGE => match wparam.0 as u32 {
            WTS_SESSION_LOCK => LOCKED.store(true, Ordering::Relaxed),
            WTS_SESSION_UNLOCK => LOCKED.store(false, Ordering::Relaxed),
            _ => {}
        },
        WM_DISPLAYCHANGE | WM_DPICHANGED => DISPLAYS_CHANGED.store(true, Ordering::Relaxed),
        _ => {}
    }
    unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
}
