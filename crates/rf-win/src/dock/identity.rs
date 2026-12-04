//! Who a running window belongs to, in the terms a pin of the Windows taskbar is written in.
//!
//! A pin of a packaged (Store or MSIX) app is its AppUserModelID, `Package.Name_publisherid!AppId`. The windows of such an app often
//! do not carry that id as a property of their own (Telegram, Spotify, WhatsApp, Claude, Windows Terminal do not): the PROCESS does,
//! through its package. Taskbar groups made from the window's property alone give those apps a group named after the program's path
//! under `WindowsApps`, which no pin matches - the dock then drew the app twice (the pin, and the running group), and drew the
//! program's icon from a path the shell cannot read (the generic white window) instead of the package's logo.
//!
//! A classic (unpackaged) program can set an explicit AppUserModelID on the PROCESS instead (`SetCurrentProcessExplicitAppUserModelID`),
//! and many do: WPS Office (`Kingsoft.Office.KPrometheus`), rustyfiles itself (`velopack.rustyfiles`), Electron apps
//! (`app.setAppUserModelId`). Microsoft recommends it when all windows of the process share one id, and the taskbar groups by it. Such a
//! window carries no id of its own, and `GetApplicationUserModelId` cannot see the process's id (it returns only a package identity),
//! so it is read with `NtQueryInformationProcess(ProcessUserModelId = 50)`, the identity the taskbar groups a process's windows by
//! (measured on Windows 11 10.0.26300: WPS's window process returns `Kingsoft.Office.KPrometheus`, exactly the id of its pinned
//! shortcut; without it the dock drew WPS twice, the pin and a group named after `wps.exe`). The class is undocumented; a Windows
//! without it, or a process that cannot be opened, falls back to the package, then to the program's path, as before.
//!
//! So the id of the process is asked for each task window that sets none, before the windows are grouped. Only reads:
//! `GetApplicationUserModelId` and `NtQueryInformationProcess` on a process handle that can do nothing but be asked about itself.

use std::collections::HashMap;

use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};

use crate::tasklist::{self, Task};

// kernel32 has had these since Windows 8; the `windows` crate feature that wraps them is not enabled here, and two read-only calls
// do not justify one.
unsafe extern "system" {
    fn GetApplicationUserModelId(process: HANDLE, len: *mut u32, id: *mut u16) -> i32;
}

// ntdll's ProcessUserModelId (50), the undocumented class the taskbar groups a process's windows by (see the module). The buffer is
// `{ u32 flags; u16 length_in_bytes; WCHAR id[length / 2]; }` (US20150326690); bit 0x1000 in the flags says the string is an explicit
// AppUserModelID, not the program's path or the shortcut the process was launched from. Measured on Windows 11 10.0.26300: WPS
// Office's window process gives 0x5000 and `Kingsoft.Office.KPrometheus`; a process with no explicit id gives 0x0100 and its program.
#[link(name = "ntdll")]
unsafe extern "system" {
    fn NtQueryInformationProcess(process: HANDLE, class: u32, info: *mut std::ffi::c_void, len: u32, written: *mut u32) -> i32;
}

/// The identity the taskbar groups a process's windows by: the explicit AppUserModelID the process set for itself, else the
/// AppUserModelID of the package it runs in. `None` for a program that sets neither (the caller groups it by its path).
pub fn process_aumid(pid: u32) -> Option<String> {
    explicit_aumid(pid).or_else(|| packaged_aumid(pid))
}

/// `NtQueryInformationProcess(ProcessUserModelId = 50)`: the explicit AppUserModelID a classic program set on its process
/// (`SetCurrentProcessExplicitAppUserModelID`). `None` for a process that sets none (the class then names its program or shortcut),
/// for a process that cannot be opened, or for a Windows that does not know the class.
fn explicit_aumid(pid: u32) -> Option<String> {
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u8; 1024];
        let mut written = 0u32;
        let status = NtQueryInformationProcess(h, 50, buf.as_mut_ptr() as *mut _, buf.len() as u32, &mut written);
        let _ = CloseHandle(h);
        // NTSTATUS >= 0 is success; a Windows without the class answers STATUS_INVALID_INFO_CLASS.
        if status < 0 {
            return None;
        }
        explicit_aumid_from_info(&buf, written)
    }
}

/// The explicit id in a `ProcessUserModelId` buffer, when the flags say it holds one. Pure, so the layout is tested without a process.
fn explicit_aumid_from_info(buf: &[u8], written: u32) -> Option<String> {
    let written = written as usize;
    if written < 6 || written > buf.len() {
        return None;
    }
    let flags = u32::from_le_bytes(buf[0..4].try_into().ok()?);
    let len = u16::from_le_bytes(buf[4..6].try_into().ok()?) as usize;
    // 0x1000: an explicit AppUserModelID (not the program's path or the launching shortcut). The length counts bytes, not characters.
    if flags & 0x1000 == 0 || len == 0 || len % 2 != 0 || 6 + len > written {
        return None;
    }
    let units: Vec<u16> = buf[6..6 + len].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
    let id = String::from_utf16_lossy(&units);
    let id = id.trim_end_matches('\0');
    (!id.is_empty()).then(|| id.to_string())
}

/// The AppUserModelID of the package a process runs in (`None` for a program that is not packaged, or that cannot be asked).
fn packaged_aumid(pid: u32) -> Option<String> {
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut len = 512u32;
        let mut buf = vec![0u16; len as usize];
        let r = GetApplicationUserModelId(h, &mut len, buf.as_mut_ptr());
        let _ = CloseHandle(h);
        // 0 is success; `len` counts the terminating NUL
        (r == 0 && len > 1).then(|| String::from_utf16_lossy(&buf[..(len - 1) as usize]))
    }
}

/// Gives every task window that sets no AppUserModelID the one its process has (the explicit id it set, else its package's), asked
/// with `lookup` once per process.
pub fn with_process_ids(tasks: Vec<Task>, mut lookup: impl FnMut(u32) -> Option<String>) -> Vec<Task> {
    let mut seen: HashMap<u32, Option<String>> = HashMap::new();
    tasks
        .into_iter()
        .map(|mut t| {
            if t.app_id.is_none() {
                t.app_id = seen.entry(t.pid).or_insert_with(|| lookup(t.pid)).clone();
            }
            t
        })
        .collect()
}

/// The task windows as the dock groups them: like the taskbar's buttons, by the window's AppUserModelID, else the process's (the
/// explicit one it set, else its package's), else the program. Blocks (it opens a handle to every program that has a window): a worker
/// thread.
pub fn running_groups() -> Vec<(String, Vec<Task>)> {
    tasklist::grouped(with_process_ids(tasklist::tasks(), process_aumid))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn task(hwnd: isize, pid: u32, exe: &str, id: Option<&str>) -> Task {
        Task { hwnd, title: String::new(), pid, exe: Some(PathBuf::from(exe)), app_id: id.map(String::from), minimized: false, relaunch: None }
    }

    // The identities below are the ones found on this machine (see the dock_probe example): the windows of these apps set no
    // AppUserModelID, their processes' packages have the ids on the right.
    const TELEGRAM: &str = "TelegramMessengerLLP.TelegramDesktop_t4vj0pshhgkwm!Telegram.TelegramDesktop.Store";
    const WHATSAPP: &str = "5319275A.WhatsAppDesktop_cv1g1gvanyjgm!App";

    #[test]
    fn a_window_without_an_id_takes_its_process_s_and_one_with_an_id_keeps_it() {
        let tasks = vec![
            task(1, 10, r"C:\Program Files\WindowsApps\telegrammessengerllp.telegramdesktop_7.3.3.0_x64__t4vj0pshhgkwm\telegram.exe", None),
            task(2, 11, r"C:\Program Files\Google\Chrome\Application\chrome.exe", Some("Chrome")),
            task(3, 12, r"C:\Users\x\AppData\Local\Discord\app-1\discord.exe", None),
            task(4, 13, r"C:\Program Files\WindowsApps\5319275a.whatsappdesktop_2.2642.101.0_x64__cv1g1gvanyjgm\whatsapp.root.exe", None),
        ];
        let out = with_process_ids(tasks, |pid| match pid {
            10 => Some(TELEGRAM.to_string()),
            13 => Some(WHATSAPP.to_string()),
            11 => Some("never asked".to_string()),
            _ => None,
        });
        assert_eq!(out[0].app_id.as_deref(), Some(TELEGRAM));
        assert_eq!(out[1].app_id.as_deref(), Some("Chrome"), "the window's own id wins");
        assert_eq!(out[2].app_id, None, "a program that sets neither id stays grouped by its path");
        assert_eq!(out[0].group(), TELEGRAM.to_lowercase());
        assert_eq!(out[3].group(), WHATSAPP.to_lowercase(), "no longer a group named after a path under WindowsApps");
    }

    #[test]
    fn a_process_is_asked_once_however_many_windows_it_has() {
        let tasks = vec![task(1, 10, "a.exe", None), task(2, 10, "a.exe", None), task(3, 10, "a.exe", None), task(4, 20, "b.exe", None)];
        let mut asked = Vec::new();
        let out = with_process_ids(tasks, |pid| {
            asked.push(pid);
            Some(format!("P{pid}_x!A"))
        });
        assert_eq!(asked, vec![10, 20]);
        assert!(out.iter().take(3).all(|t| t.app_id.as_deref() == Some("P10_x!A")));
        // so the three windows form one group
        assert_eq!(tasklist::grouped(out).len(), 2);
    }

    /// A `ProcessUserModelId` buffer as the class writes it: flags, length in bytes, the UTF-16 id.
    fn info(flags: u32, id: &str) -> Vec<u8> {
        let units: Vec<u16> = id.encode_utf16().collect();
        let len = (units.len() * 2) as u16;
        let mut buf = Vec::with_capacity(6 + len as usize);
        buf.extend_from_slice(&flags.to_le_bytes());
        buf.extend_from_slice(&len.to_le_bytes());
        for u in units {
            buf.extend_from_slice(&u.to_le_bytes());
        }
        buf
    }

    #[test]
    fn an_explicit_process_id_is_read_and_a_path_or_shortcut_is_not() {
        // The bytes measured on Windows 11 10.0.26300 for WPS Office's window process (pid 12684 of that run) and rustyfiles' own.
        let wps = info(0x5000, "Kingsoft.Office.KPrometheus");
        assert_eq!(explicit_aumid_from_info(&wps, wps.len() as u32).as_deref(), Some("Kingsoft.Office.KPrometheus"));
        let ours = info(0x5080, "velopack.nitro-explorer");
        assert_eq!(explicit_aumid_from_info(&ours, ours.len() as u32).as_deref(), Some("velopack.nitro-explorer"));
        // no explicit id: the class names the program (WPS helper) or the shortcut the process came from (WeChat)
        for (flags, path) in [
            (0x0100, r"C:\Program Files\Kingsoft\WPS Office\12.1.0.29670\office6\wps.exe"),
            (0x0801, r"C:\ProgramData\Microsoft\Windows\Start Menu\Programs\微信\微信.lnk"),
        ] {
            let buf = info(flags, path);
            assert_eq!(explicit_aumid_from_info(&buf, buf.len() as u32), None, "{flags:#x} {path}");
        }
        // an explicit id cut short, an odd length and no id at all are refused, not half-read
        let full = info(0x5000, "Kingsoft.Office.KPrometheus");
        assert_eq!(explicit_aumid_from_info(&full, full.len() as u32 - 2), None);
        let mut odd = info(0x5000, "x");
        odd[4] = 1;
        assert_eq!(explicit_aumid_from_info(&odd, odd.len() as u32), None);
        let mut empty = info(0x5000, "");
        empty[4] = 0;
        assert_eq!(explicit_aumid_from_info(&empty, empty.len() as u32), None);
    }

    #[test]
    fn the_wps_window_joins_the_pin_that_launched_it() {
        // The pin starts ksolaunch.exe and names Kingsoft.Office.KPrometheus; the window belongs to wps.exe, which sets the id on its
        // process. Matching by program alone drew WPS twice (the pin, and a running group named after wps.exe).
        use crate::dock::model::{IconSource, Launch, PinnedApp, pin_matches};
        let launcher = r"C:\Program Files\Kingsoft\WPS Office\ksolaunch.exe";
        let pin = PinnedApp {
            name: "WPS Office".into(),
            aumid: Some("kingsoft.office.kprometheus".into()),
            exe: Some(launcher.to_lowercase()),
            launch: Launch::Exe { path: PathBuf::from(launcher), args: String::new() },
            icon: IconSource::File(PathBuf::from(launcher)),
        };
        let mut t = task(1, 12684, r"C:\Program Files\Kingsoft\WPS Office\12.1.0.29670\office6\wps.exe", None);
        let buf = info(0x5000, "Kingsoft.Office.KPrometheus");
        t.app_id = explicit_aumid_from_info(&buf, buf.len() as u32);
        assert_eq!(t.group(), "kingsoft.office.kprometheus");
        assert!(pin_matches(&pin, &t.group(), std::slice::from_ref(&t)));
    }

    #[test]
    fn the_real_process_of_a_plain_program_has_no_explicit_or_package_id() {
        // this test's own process is not packaged and sets no explicit id
        assert_eq!(process_aumid(std::process::id()), None);
        assert_eq!(process_aumid(0), None);
    }
}
