//! A black screen with the date and time. It covers every monitor and only leaves the glow and
//! the lyrics, which stay above it. A click or a key takes it away again.
//! It draws once a minute, so plain GDI does, and the graphics card can sleep.

use std::{
    sync::{
        Once,
        atomic::{AtomicBool, Ordering},
    },
    thread,
};

use windows::{
    Win32::{
        Foundation::{COLORREF, HANDLE, HWND, LPARAM, LRESULT, RECT, WPARAM},
        Globalization::{
            DATE_LONGDATE, GetDateFormatEx, GetLocaleInfoEx, GetTimeFormatEx,
            LOCALE_IREADINGLAYOUT, TIME_NOSECONDS,
        },
        Graphics::Gdi::*,
        System::{LibraryLoader::GetModuleHandleW, SystemInformation::GetLocalTime},
        UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
    core::{HSTRING, PCWSTR, Result, w},
};

use super::window;

const CLASS_NAME: PCWSTR = w!("AfterglowBlackScreen");
const TIMER: usize = 1;

/// A line of text. Top and size are shares of a monitor's height.
struct Line {
    top: f32,
    size: f32,
    font: PCWSTR,
    color: COLORREF,
}

/// Together they end above where most lyrics begin.
const TIME: Line = Line {
    top: 0.02,
    size: 0.09,
    font: w!("Segoe UI Semibold"),
    color: COLORREF(0xe6e6e6),
};
const DATE: Line = Line {
    top: 0.133,
    size: 0.024,
    font: w!("Segoe UI"),
    color: COLORREF(0xa0a0a0),
};
/// Where the clock ends, as a share of a monitor's height.
pub const CLOCK_BOTTOM: f32 = DATE.top + DATE.size * 4.0 / 3.0;
/// Every minute the text moves a bit, by this share of a monitor's width and in this many steps.
/// On an OLED, it would burn in if it always stood still.
const DRIFT: f32 = 0.002;
const DRIFT_STEPS: u16 = 11;

static ON: AtomicBool = AtomicBool::new(false);

pub fn is_on() -> bool {
    ON.load(Ordering::Relaxed)
}

/// Covers everything until the user clicks or presses a key. Calls `changed` when that begins and
/// when it ends. Does nothing if it is on already.
pub fn show(changed: impl Fn() + Send + 'static) {
    if ON.swap(true, Ordering::Relaxed) {
        return;
    }
    thread::spawn(move || {
        changed();
        if let Err(e) = run() {
            eprintln!("could not show the black screen: {e}");
        }
        ON.store(false, Ordering::Relaxed);
        changed();
    });
}

fn run() -> Result<()> {
    let window = create()?;
    unsafe {
        if !SetForegroundWindow(window).as_bool() {
            // Keys would go to an app that nobody can see.
            eprintln!("the black screen can't get the keyboard");
            let _ = DestroyWindow(window);
        }
        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).0 > 0 {
            DispatchMessageW(&message);
        }
    }
    Ok(())
}

fn create() -> Result<HWND> {
    static REGISTER: Once = Once::new();
    let bounds = all_monitors();
    unsafe {
        let instance = GetModuleHandleW(None)?.into();
        REGISTER.call_once(|| {
            let class = WNDCLASSW {
                lpfnWndProc: Some(on_message),
                hInstance: instance,
                hbrBackground: HBRUSH(GetStockObject(BLACK_BRUSH).0),
                lpszClassName: CLASS_NAME,
                ..Default::default()
            };
            // A failure here shows up as an error from CreateWindowExW below.
            RegisterClassW(&class);
        });
        let window = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
            CLASS_NAME,
            w!("Afterglow black screen"),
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
        // Or our own glow and lyrics would hide, as they do for other full-screen apps.
        SetPropW(window, w!("NonRudeHWND"), Some(HANDLE(1 as _)))?;
        begin_minute(window);
        let _ = ShowWindow(window, SW_SHOW);
        Ok(window)
    }
}

fn all_monitors() -> RECT {
    let [left, top, width, height] = [
        SM_XVIRTUALSCREEN,
        SM_YVIRTUALSCREEN,
        SM_CXVIRTUALSCREEN,
        SM_CYVIRTUALSCREEN,
    ]
    .map(|size| unsafe { GetSystemMetrics(size) });
    RECT {
        left,
        top,
        right: left + width,
        bottom: top + height,
    }
}

/// Tells screen readers the time, and comes back when it changes.
fn begin_minute(window: HWND) {
    let [time, date] = now_in_words().map(|text| String::from_utf16_lossy(&text));
    let title = format!("Afterglow black screen, {time}, {date}. Press a key to go back.");
    // If it fails, the picture is still right.
    let _ = unsafe { SetWindowTextW(window, &HSTRING::from(title)) };
    let now = unsafe { GetLocalTime() };
    let left = 60_000 - (u32::from(now.wSecond) * 1000 + u32::from(now.wMilliseconds)).min(59_999);
    // If it fails, the time stands still until the screen is opened again.
    unsafe { SetTimer(Some(window), TIMER, left, None) };
}

/// Volume and media keys belong to the music, and the others here only begin a shortcut.
fn ends_it(key: VIRTUAL_KEY) -> bool {
    let shortcut = [VK_SHIFT, VK_CONTROL, VK_MENU, VK_LWIN, VK_RWIN].contains(&key);
    let media = (VK_BROWSER_BACK.0..=VK_LAUNCH_APP2.0).contains(&key.0);
    !shortcut && !media
}

unsafe extern "system" fn on_message(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    /// Set in a key message while the key is held down.
    const HELD: isize = 1 << 30;
    let close = || {
        // Fails only if the window is gone.
        let _ = unsafe { PostMessageW(Some(window), WM_CLOSE, WPARAM(0), LPARAM(0)) };
    };
    match message {
        WM_PAINT => {
            paint(window);
            return LRESULT(0);
        }
        // The clock may have jumped while the PC was asleep.
        WM_TIMER | WM_TIMECHANGE | WM_POWERBROADCAST => {
            begin_minute(window);
            let _ = unsafe { InvalidateRect(Some(window), None, false) };
        }
        WM_DISPLAYCHANGE => {
            let RECT {
                left,
                top,
                right,
                bottom,
            } = all_monitors();
            let (width, height) = (right - left, bottom - top);
            unsafe {
                let _ = SetWindowPos(window, None, left, top, width, height, SWP_NOZORDER);
                let _ = InvalidateRect(Some(window), None, true);
            }
        }
        WM_SETCURSOR => {
            unsafe { SetCursor(None) };
            return LRESULT(1);
        }
        // Not on the press: what is behind would then get the release, and open its menu.
        WM_LBUTTONUP | WM_RBUTTONUP | WM_MBUTTONUP => close(),
        // The key that opened this may still be held down.
        WM_KEYDOWN | WM_SYSKEYDOWN
            if lparam.0 & HELD == 0 && ends_it(VIRTUAL_KEY(wparam.0 as u16)) =>
        {
            close()
        }
        // The user went to another app, for example with Alt+Tab. It must not stay covered.
        WM_ACTIVATE if wparam.0 as u32 & 0xffff == WA_INACTIVE => close(),
        WM_DESTROY => unsafe { PostQuitMessage(0) },
        _ => {}
    }
    unsafe { DefWindowProcW(window, message, wparam, lparam) }
}

/// The time and the date, written as the user's Windows settings say.
fn now_in_words() -> [Vec<u16>; 2] {
    let (mut time, mut date) = ([0; 160], [0; 160]);
    let (time_length, date_length) = unsafe {
        (
            GetTimeFormatEx(PCWSTR::null(), TIME_NOSECONDS, None, None, Some(&mut time)),
            GetDateFormatEx(
                PCWSTR::null(),
                DATE_LONGDATE,
                None,
                None,
                Some(&mut date),
                None,
            ),
        )
    };
    // The lengths include the final zero.
    let text = |buffer: &[u16], length: i32| buffer[..(length - 1).max(0) as usize].to_vec();
    [text(&time, time_length), text(&date, date_length)]
}

/// Whether the user's language does, such as Arabic. Otherwise the parts of the date get mixed up.
fn reads_right_to_left() -> bool {
    let mut layout = [0; 2];
    unsafe { GetLocaleInfoEx(PCWSTR::null(), LOCALE_IREADINGLAYOUT, Some(&mut layout)) };
    layout[0] == u16::from(b'1')
}

fn paint(window: HWND) {
    let [time, date] = now_in_words();
    let step = unsafe { GetLocalTime() }.wMinute % DRIFT_STEPS;
    let drift = (f32::from(step) - f32::from(DRIFT_STEPS / 2)) * DRIFT;
    let origin = all_monitors();
    let alignment = if reads_right_to_left() {
        TA_CENTER | TA_RTLREADING
    } else {
        TA_CENTER
    };
    let mut paint = PAINTSTRUCT::default();
    unsafe {
        let canvas = BeginPaint(window, &mut paint);
        SetTextAlign(canvas, alignment);
        SetBkColor(canvas, COLORREF(0));
        for monitor in window::monitors() {
            let area = RECT {
                left: monitor.bounds.left - origin.left,
                top: monitor.bounds.top - origin.top,
                right: monitor.bounds.right - origin.left,
                bottom: monitor.bounds.bottom - origin.top,
            };
            write(canvas, area, drift, &time, &TIME);
            write(canvas, area, drift, &date, &DATE);
        }
        let _ = EndPaint(window, &paint);
    }
}

fn write(canvas: HDC, area: RECT, drift: f32, text: &[u16], line: &Line) {
    let width = (area.right - area.left) as f32;
    let height = (area.bottom - area.top) as f32;
    let size = (line.size * height) as i32;
    let center = area.left + (width * (0.5 + drift)) as i32;
    let top = area.top + (line.top * height) as i32;
    // Blackens the whole row in the same go: the text before may have been wider.
    let row = RECT {
        top,
        bottom: top + size * 4 / 3,
        ..area
    };
    unsafe {
        let font = CreateFontW(
            -size,
            0,
            0,
            0,
            FW_NORMAL.0 as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            ANTIALIASED_QUALITY,
            0,
            line.font,
        );
        let before = SelectObject(canvas, font.into());
        SetTextColor(canvas, line.color);
        let _ = ExtTextOutW(
            canvas,
            center,
            top,
            ETO_OPAQUE,
            Some(&row),
            PCWSTR(text.as_ptr()),
            text.len() as u32,
            None,
        );
        SelectObject(canvas, before);
        let _ = DeleteObject(font.into());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_end_it_except_those_for_music_and_shortcuts() {
        for key in [VK_ESCAPE, VK_SPACE, VK_RETURN, VK_A, VK_F5] {
            assert!(ends_it(key), "{key:?}");
        }
        for key in [
            VK_VOLUME_UP,
            VK_VOLUME_MUTE,
            VK_MEDIA_PLAY_PAUSE,
            VK_MEDIA_NEXT_TRACK,
            VK_LWIN,
            VK_SHIFT,
        ] {
            assert!(!ends_it(key), "{key:?}");
        }
    }

    #[test]
    fn writes_the_time_and_the_date() {
        let [time, date] = now_in_words().map(|text| String::from_utf16(&text).unwrap());
        assert!(time.contains(|c: char| c.is_numeric()), "{time}");
        assert!(date.chars().count() > 5 && !date.contains('\0'), "{date}");
    }
}
