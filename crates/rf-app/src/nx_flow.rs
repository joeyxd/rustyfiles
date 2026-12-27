//! nx: Win+E is offered to Nitro's stage before a window of the Explorer opens (Nitro's `product/flow/explorer/LIVE.md` section 3). Only
//! Win+E asks: a folder that another program opens, "Show in folder" and the Open and Save windows never do. Nitro closed, busy or
//! broken costs at most [`WAIT_MS`], and then the window opens as it always did.

use gpui::App;
use serde_json::json;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::SystemInformation::GetTickCount64;
use windows::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, FindWindowW, GetWindowThreadProcessId, SMTO_ABORTIFHUNG, SMTO_BLOCK, SendMessageTimeoutW, WM_COPYDATA,
};
use windows::core::{PCWSTR, w};

/// The hidden window of Nitro's app that shows the stage.
const DOOR: PCWSTR = w!("NitroFlowDoor");
const MAGIC: usize = 0x4E46_4C57;
/// Nitro shows the stage in 10 to 40 ms; the rest is for a PC whose processor is full, where he would get the old window by chance.
const WAIT_MS: u32 = 400;

/// Asks the window of this class to show the stage. True only when it says that it does.
fn offered(class: PCWSTR) -> bool {
    // SAFETY: the class name ends in NUL; the message's text outlives the call, which waits for the answer
    unsafe {
        let Some(door) = FindWindowW(class, None).ok().filter(|door| !door.is_invalid()) else { return false };
        // (he pressed the key here: the stage may come to the front)
        let mut app = 0;
        GetWindowThreadProcessId(door, Some(&mut app));
        let _ = AllowSetForegroundWindow(app);
        ask(door)
    }
}

unsafe fn ask(door: HWND) -> bool {
    // (after `until` this window opens its own: a stage that hears it late shows nothing)
    let until = unsafe { GetTickCount64() } + u64::from(WAIT_MS);
    let mut text = json!({"v": 1, "type": "flow:open", "path": null, "select": null, "until": until}).to_string().into_bytes();
    let data = COPYDATASTRUCT { dwData: MAGIC, cbData: text.len() as u32, lpData: text.as_mut_ptr().cast() };
    let mut answer = 0;
    // SAFETY: see `offered`
    let sent = unsafe {
        SendMessageTimeoutW(door, WM_COPYDATA, WPARAM(0), LPARAM(&raw const data as isize), SMTO_ABORTIFHUNG | SMTO_BLOCK, WAIT_MS, Some(&mut answer))
    };
    sent.0 != 0 && answer == 1
}

fn taken_by(class: PCWSTR, arg: Option<&str>) -> bool {
    arg == Some(crate::workspace::WIN_E_ARG) && offered(class)
}

/// Whether a start of the program was Win+E and the stage shows it: this process has nothing more to do.
pub(crate) fn taken(arg: Option<&str>) -> bool {
    taken_by(DOOR, arg)
}

/// Win+E caught by this program's own keys: the stage is asked beside the drawing loop, and `open` runs on it when the stage does not
/// take it.
pub(crate) fn first(cx: &mut App, open: impl FnOnce(&mut App) + 'static) {
    // SAFETY: the class name ends in NUL
    if unsafe { FindWindowW(DOOR, None) }.is_err() {
        return open(cx);
    }
    let asked = cx.background_executor().spawn(async { offered(DOOR) });
    cx.spawn(async move |cx| {
        if !asked.await {
            cx.update(open);
        }
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use super::{MAGIC, WAIT_MS, taken_by};
    use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
    use std::time::{Duration, Instant};
    use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows::Win32::System::DataExchange::COPYDATASTRUCT;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DispatchMessageW, GWLP_USERDATA, GetMessageW, GetWindowLongPtrW, MSG, PostMessageW, RegisterClassW,
        SetWindowLongPtrW, WINDOW_EX_STYLE, WINDOW_STYLE, WM_APP, WM_COPYDATA, WNDCLASSW,
    };
    use windows::core::{PCWSTR, w};

    static ASKED: AtomicU32 = AtomicU32::new(0);
    static RIGHT: AtomicU32 = AtomicU32::new(0);

    /// Nitro's app as the test wants it: answers what its number says, or sleeps first when that is 100 or more (in ms).
    unsafe extern "system" fn app(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        if msg != WM_COPYDATA {
            return unsafe { DefWindowProcW(hwnd, msg, wp, lp) };
        }
        ASKED.fetch_add(1, Relaxed);
        // SAFETY: Windows gives the structure for the time of the message
        let (data, answer) = unsafe { (&*(lp.0 as *const COPYDATASTRUCT), GetWindowLongPtrW(hwnd, GWLP_USERDATA)) };
        let text = unsafe { std::slice::from_raw_parts(data.lpData.cast::<u8>(), data.cbData as usize) };
        let mut said: serde_json::Value = serde_json::from_slice(text).unwrap_or_default();
        let until = said.as_object_mut().and_then(|o| o.remove("until")).and_then(|u| u.as_u64()).unwrap_or(0);
        if data.dwData == MAGIC && until > 0 && said == serde_json::json!({"v": 1, "type": "flow:open", "path": null, "select": null}) {
            RIGHT.fetch_add(1, Relaxed);
        }
        if answer >= 100 {
            std::thread::sleep(Duration::from_millis(answer as u64));
            return LRESULT(1);
        }
        LRESULT(answer)
    }

    /// The window lives on a thread of its own until the returned guard says otherwise.
    fn with_app(class: PCWSTR, answer: isize, test: impl FnOnce()) {
        let class = class.0 as usize;
        let (tx, rx) = std::sync::mpsc::channel();
        let thread = std::thread::spawn(move || unsafe {
            let class = PCWSTR(class as *const u16);
            RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(app), lpszClassName: class, ..Default::default() });
            // (a plain hidden window, as Nitro's: a message-only one is not found by its class)
            let hwnd = CreateWindowExW(WINDOW_EX_STYLE(0), class, None, WINDOW_STYLE(0), 0, 0, 0, 0, None, None, None, None).unwrap();
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, answer);
            tx.send(hwnd.0 as isize).unwrap();
            let mut msg = MSG::default();
            while GetMessageW(&mut msg, None, 0, 0).as_bool() && msg.message != WM_APP {
                DispatchMessageW(&msg);
            }
        });
        let hwnd = rx.recv().unwrap();
        test();
        unsafe { PostMessageW(Some(HWND(hwnd as *mut _)), WM_APP, WPARAM(0), LPARAM(0)) }.unwrap();
        thread.join().unwrap();
    }

    /// (one test: the counts are shared)
    #[test]
    fn win_e_asks_nitro_and_any_answer_but_one_in_time_opens_the_window() {
        let win_e = Some(crate::workspace::WIN_E_ARG);
        assert!(!taken_by(w!("NxFlowTestNobody"), win_e), "Nitro is closed");
        with_app(w!("NxFlowTestYes"), 1, || {
            assert!(taken_by(w!("NxFlowTestYes"), win_e));
            assert_eq!((ASKED.load(Relaxed), RIGHT.load(Relaxed)), (1, 1), "the message of the contract");
            for other in [None, Some(r"C:\Windows"), Some("::{20D04FE0-3AEA-1069-A2D8-08002B30309D}"), Some("shell:Downloads"), Some("--background"), Some("/select,C:\\a.txt"), Some("--win-e2"), Some("")] {
                assert!(!taken_by(w!("NxFlowTestYes"), other), "{other:?}");
            }
            assert_eq!(ASKED.load(Relaxed), 1, "only Win+E asks");
        });
        for no in [0, 2] {
            let class = if no == 0 { w!("NxFlowTestNo") } else { w!("NxFlowTestTwo") };
            with_app(class, no, || assert!(!taken_by(class, win_e), "answered {no}"));
        }
        with_app(w!("NxFlowTestSlow"), 900, || {
            let asked = Instant::now();
            assert!(!taken_by(w!("NxFlowTestSlow"), win_e));
            assert!(asked.elapsed() < Duration::from_millis(u64::from(WAIT_MS) + 500), "{:?}", asked.elapsed());
        });
        assert_eq!(ASKED.load(Relaxed), 4);
    }
}
