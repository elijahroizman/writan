// Windows: keeps frames reaching the screen while messages keep arriving.
//
// GPUI presents a frame only from WM_PAINT. Its vsync thread marks the
// window invalid once per refresh, and Windows synthesizes WM_PAINT only when
// the thread has no posted or input message waiting. A held key, a 1 kHz
// mouse drag or a stream of background tasks can keep the queue busy, so GPUI
// draws frames that reach the screen seconds later (zed-industries/gpui#126).
//
// A thread-local WH_GETMESSAGE hook runs each time the UI thread takes a
// message from its queue, including key-downs that GPUI handles before they
// reach a window procedure. If other messages are waiting and the window
// still has an update region one refresh after the last paint began, the
// hook calls UpdateWindow before the message is handled. Windows then sends
// WM_PAINT straight to GPUI's window procedure, which draws and presents. A
// subclass of the window counts the calls in progress, so the hook never
// paints from inside one of GPUI's handlers, and times each paint, so painting
// takes at most half of a busy thread. Nothing runs while the queue is idle.
use std::cell::Cell;
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::Graphics::Dwm::{DWM_TIMING_INFO, DwmGetCompositionTimingInfo};
use windows_sys::Win32::Graphics::Gdi::{GetUpdateRect, UpdateWindow};
use windows_sys::Win32::System::Performance::QueryPerformanceCounter;
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, CallWindowProcW, GWLP_WNDPROC, GetQueueStatus, HHOOK, MSG, PM_REMOVE, QS_INPUT,
    QS_POSTMESSAGE, SetWindowLongPtrW, SetWindowsHookExW, UnhookWindowsHookEx, WH_GETMESSAGE,
    WM_CHAR, WM_DEADCHAR, WM_KEYDOWN, WM_NCDESTROY, WM_PAINT, WM_SYSCHAR, WM_SYSDEADCHAR,
    WM_SYSKEYDOWN, WNDPROC,
};

struct Pump {
    hwnd: HWND,
    previous: WNDPROC,
    hook: HHOOK,
    refresh: Duration,
    // Calls into the window procedure in progress, including paints.
    depth: Cell<u32>,
    paint_began: Cell<Instant>,
    paint_took: Cell<Duration>,
    // WRITAN_PAINT_LOG: one line per paint for bench/keyboard.py, with the
    // QPC ticks at its start and end and 1 if the hook forced it.
    log: Option<std::cell::RefCell<std::fs::File>>,
    forcing: Cell<bool>,
}

fn ticks() -> i64 {
    let mut t = 0;
    // SAFETY: writes the counter into a local.
    unsafe { QueryPerformanceCounter(&mut t) };
    t
}

thread_local! {
    static PUMP: Cell<Option<&'static Pump>> = const { Cell::new(None) };
}

/// Installs the hook and subclass on the main window. Later calls do nothing.
pub fn install(window: &impl raw_window_handle::HasWindowHandle) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    if PUMP.get().is_some() {
        return;
    }
    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return;
    };
    let RawWindowHandle::Win32(win) = handle.as_raw() else {
        return;
    };
    let hwnd = win.hwnd.get() as HWND;
    let mut timing = DWM_TIMING_INFO {
        cbSize: size_of::<DWM_TIMING_INFO>() as u32,
        ..unsafe { std::mem::zeroed() }
    };
    // SAFETY: a null window asks for the desktop composition timing, written
    // into a zeroed struct whose size field is set.
    let rate = unsafe { DwmGetCompositionTimingInfo(std::ptr::null_mut(), &mut timing) } == 0;
    let ratio = timing.rateRefresh;
    let refresh = if rate && ratio.uiNumerator != 0 && ratio.uiDenominator != 0 {
        Duration::from_secs_f64(ratio.uiDenominator as f64 / ratio.uiNumerator as f64)
    } else {
        Duration::from_micros(16_667)
    };
    // SAFETY: both calls run on the UI thread that owns `hwnd`. The hook is
    // thread-local, so it needs no module handle. The pump is leaked so the
    // callbacks can reach it until WM_NCDESTROY removes them.
    unsafe {
        let hook = SetWindowsHookExW(
            WH_GETMESSAGE,
            Some(hook),
            std::ptr::null_mut(),
            GetCurrentThreadId(),
        );
        if hook.is_null() {
            return;
        }
        let pump = Box::leak(Box::new(Pump {
            hwnd,
            previous: None,
            hook,
            // A little under one refresh, so timer jitter never skips one.
            refresh: refresh.mul_f32(0.9),
            depth: Cell::new(0),
            paint_began: Cell::new(Instant::now()),
            paint_took: Cell::new(Duration::ZERO),
            log: std::env::var_os("WRITAN_PAINT_LOG")
                .and_then(|path| std::fs::File::create(path).ok())
                .map(std::cell::RefCell::new),
            forcing: Cell::new(false),
        }));
        let previous = SetWindowLongPtrW(hwnd, GWLP_WNDPROC, subclass as *const () as isize);
        if previous == 0 {
            UnhookWindowsHookEx(hook);
            return;
        }
        pump.previous = std::mem::transmute::<isize, WNDPROC>(previous);
        PUMP.set(Some(pump));
    }
}

unsafe extern "system" fn hook(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == 0
        && wparam == PM_REMOVE as usize
        && let Some(pump) = PUMP.get()
        && pump.depth.get() == 0
    {
        // SAFETY: for HC_ACTION, lparam points at the message being returned.
        let message = unsafe { (*(lparam as *const MSG)).message };
        // A character follows its key-down. Paint before the key-down
        // instead, so no frame shows the key without its letter.
        let typing = matches!(message, WM_CHAR | WM_DEADCHAR | WM_SYSCHAR | WM_SYSDEADCHAR);
        // GPUI draws inside key dispatch, so a paint just before a key-down
        // can push that key's own frame back. Give key-downs two refreshes.
        let key = matches!(message, WM_KEYDOWN | WM_SYSKEYDOWN);
        let wait = pump.refresh * if key { 2 } else { 1 };
        let since = pump.paint_began.get().elapsed();
        if message != WM_PAINT
            && !typing
            && since >= wait.max(pump.paint_took.get() * 2)
            // Only a busy queue holds WM_PAINT back. With nothing else
            // waiting, Windows sends it right after this message.
            // SAFETY: reads this thread's queue state.
            && unsafe { GetQueueStatus(QS_INPUT | QS_POSTMESSAGE) } >> 16 != 0
            // SAFETY: a null rectangle only asks whether an update region exists.
            && unsafe { GetUpdateRect(pump.hwnd, std::ptr::null_mut(), 0) } != 0
        {
            pump.forcing.set(true);
            // SAFETY: sends WM_PAINT to this thread's own window. No call
            // into its window procedure is in progress.
            unsafe { UpdateWindow(pump.hwnd) };
            pump.forcing.set(false);
        }
    }
    // SAFETY: passes the same arguments on, as every hook must.
    unsafe { CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam) }
}

unsafe extern "system" fn subclass(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let Some(pump) = PUMP.get().filter(|pump| pump.hwnd == hwnd) else {
        return 0;
    };
    let call = |msg, wparam, lparam| {
        pump.depth.set(pump.depth.get() + 1);
        // SAFETY: forwards to GPUI's window procedure for its own window.
        let result = unsafe { CallWindowProcW(pump.previous, hwnd, msg, wparam, lparam) };
        pump.depth.set(pump.depth.get() - 1);
        result
    };
    match msg {
        WM_PAINT => {
            let began = Instant::now();
            let start = ticks();
            let result = call(msg, wparam, lparam);
            pump.paint_began.set(began);
            pump.paint_took.set(began.elapsed());
            if let Some(log) = &pump.log {
                use std::io::Write;
                let _ = writeln!(
                    log.borrow_mut(),
                    "{start} {} {}",
                    ticks(),
                    pump.forcing.get() as u8
                );
            }
            result
        }
        WM_NCDESTROY => {
            PUMP.set(None);
            // SAFETY: restores GPUI's procedure and removes the hook before
            // the window goes away. The leaked pump stays valid for `call`.
            unsafe {
                SetWindowLongPtrW(
                    hwnd,
                    GWLP_WNDPROC,
                    std::mem::transmute::<WNDPROC, isize>(pump.previous),
                );
                UnhookWindowsHookEx(pump.hook);
            }
            call(msg, wparam, lparam)
        }
        _ => call(msg, wparam, lparam),
    }
}
