// nx: One request and reply on a local pipe private to the current user.

use std::fs::File;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::sync::{Arc, Weak, mpsc};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{ERROR_PIPE_CONNECTED, HANDLE, HLOCAL, LocalFree};
use windows::Win32::Security::Authorization::{ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1};
use windows::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_FLAGS_AND_ATTRIBUTES, FILE_GENERIC_READ, FILE_GENERIC_WRITE,
    FILE_SHARE_NONE, FlushFileBuffers, OPEN_EXISTING, PIPE_ACCESS_DUPLEX,
};
use windows::Win32::System::IO::CancelSynchronousIo;
use windows::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE,
    PIPE_UNLIMITED_INSTANCES, PIPE_WAIT, PeekNamedPipe,
};
use windows::Win32::System::Threading::{GetCurrentThreadId, OpenThread, THREAD_TERMINATE};
use windows::core::{HRESULT, PCWSTR};

use crate::wide::wide;

/// The longest request (DOOR.md 4.1: an act of 20,000 things); the pipe's own buffers stay small, a long line just takes more reads.
const LIMIT: usize = 4 * 1024 * 1024;
const BUFFER: u32 = 64 * 1024;
const TOO_LONG: &str = r#"{"ok":false,"error":"Request exceeds 4 MiB","code":"bad_request"}"#;
const PIPE_ENV: &str = "NITRO_EXPLORER_CONTROL_PIPE";
const POLL: Duration = Duration::from_millis(10);
const CLIENT_LIMIT: Duration = Duration::from_secs(10);
/// How long a copy that is still closing may keep the pipe's name, and how often it is looked at.
const NAME_WAIT: Duration = Duration::from_secs(60);
const NAME_POLL: Duration = Duration::from_millis(200);
type WatchedClient = (Instant, Weak<OwnedHandle>);

/// The one who asked, for a handler that waits: until when it is served, and whether it is still there.
pub struct Client<'a> {
    pub deadline: Instant,
    pipe: &'a File,
}

impl Client<'_> {
    pub fn gone(&self) -> bool {
        // SAFETY: the pipe is open as long as it is borrowed, and nobody else reads or writes it while the handler runs
        unsafe { PeekNamedPipe(HANDLE(self.pipe.as_raw_handle()), None, 0, None, None, None) }.is_err()
    }
}

fn default_name() -> String {
    let user = std::env::var("USERNAME").unwrap_or_default().to_lowercase();
    format!(r"\\.\pipe\nitro-explorer-control-{user}-{}", crate::single_instance::session_id())
}

fn pipe_name() -> Option<String> {
    let name = std::env::var_os(PIPE_ENV).map_or_else(|| Some(default_name()), |s| s.into_string().ok())?;
    (name.to_ascii_lowercase().starts_with(r"\\.\pipe\") && !name.contains('\0')).then_some(name)
}

fn sddl(sid: &str) -> String {
    format!("D:P(A;;GA;;;{sid})")
}

struct Descriptor(usize);

impl Drop for Descriptor {
    fn drop(&mut self) {
        let _ = unsafe { LocalFree(Some(HLOCAL(self.0 as *mut _))) };
    }
}

fn listener(name: &[u16], sd: &Descriptor, first: bool) -> Option<File> {
    let attrs = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: sd.0 as *mut _,
        bInheritHandle: false.into(),
    };
    let access = if first { PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE } else { PIPE_ACCESS_DUPLEX };
    let pipe = unsafe {
        CreateNamedPipeW(PCWSTR(name.as_ptr()), access, PIPE_TYPE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
            PIPE_UNLIMITED_INSTANCES, BUFFER, BUFFER + 2, 0, Some(&attrs))
    };
    (!pipe.is_invalid()).then(|| unsafe { File::from_raw_handle(pipe.0) })
}

/// The first listener once the name is free. Only one process may hold the name, and after a restart or an update the old copy can
/// take seconds to end on a busy PC: without this wait the new copy had no control door until its next start.
fn listener_when_free(name: &[u16], sd: &Descriptor, wait: Duration) -> Option<File> {
    let started = Instant::now();
    loop {
        std::thread::sleep(NAME_POLL.min(wait.checked_sub(started.elapsed())?));
        if let Some(pipe) = listener(name, sd, true) {
            log::info!("control pipe: its name is free after {} ms", started.elapsed().as_millis());
            return Some(pipe);
        }
    }
}

pub fn serve(handler: impl Fn(String) -> String + Send + Sync + 'static) -> bool {
    serve_clients(move |line, _| handler(line))
}

/// Passes the client to handlers that wait for work on another thread.
pub fn serve_clients(handler: impl Fn(String, &Client) -> String + Send + Sync + 'static) -> bool {
    let Some(name) = pipe_name() else { return false };
    if std::env::var_os("NITRO_EXPLORER_CONFIG_DIR").is_some() && name.eq_ignore_ascii_case(&default_name()) {
        return false;
    }
    serve_at(&name, CLIENT_LIMIT, handler)
}

pub(crate) fn serve_at(name: &str, limit: Duration, handler: impl Fn(String, &Client) -> String + Send + Sync + 'static) -> bool {
    let Some(sid) = crate::dock::startuser::current_sid() else { return false };
    let mut sd = PSECURITY_DESCRIPTOR::default();
    let text = wide(sddl(&sid));
    if unsafe { ConvertStringSecurityDescriptorToSecurityDescriptorW(PCWSTR(text.as_ptr()), SDDL_REVISION_1, &mut sd, None) }.is_err() {
        return false;
    }
    let sd = Descriptor(sd.0 as usize);
    let name = wide(name);
    let free_now = listener(&name, &sd, true);
    let (watch, clients) = mpsc::channel();
    if std::thread::Builder::new().name("nx-control-watchdog".into()).spawn(move || watch_clients(clients)).is_err() {
        return false;
    }
    let handler = Arc::new(handler);
    std::thread::Builder::new().name("nx-control-pipe".into()).spawn(move || {
        let Some(mut pipe) = free_now.or_else(|| listener_when_free(&name, &sd, NAME_WAIT)) else {
            log::warn!("control pipe: another copy keeps its name, this one has no control door");
            return;
        };
        loop {
            let handle = HANDLE(pipe.as_raw_handle());
            let connected = match unsafe { ConnectNamedPipe(handle, None) } {
                Ok(()) => true,
                Err(e) => e.code() == HRESULT::from_win32(ERROR_PIPE_CONNECTED.0),
            };
            let deadline = Instant::now() + limit;
            let next = listener(&name, &sd, false);
            if connected {
                let handler = handler.clone();
                let watch = watch.clone();
                let _ = std::thread::Builder::new().name("nx-control-client".into()).spawn(move || {
                    let Ok(thread) = (unsafe { OpenThread(THREAD_TERMINATE, false, GetCurrentThreadId()) }) else { return };
                    let thread = Arc::new(unsafe { OwnedHandle::from_raw_handle(thread.0) });
                    if watch.send((deadline, Arc::downgrade(&thread))).is_ok() {
                        serve_client(pipe, deadline, &*handler);
                    }
                });
            }
            let Some(next) = next else {
                log::warn!("control pipe: could not create another listener");
                break;
            };
            pipe = next;
        }
    }).is_ok()
}

fn watch_clients(clients: mpsc::Receiver<WatchedClient>) {
    let mut active: Vec<WatchedClient> = Vec::new();
    loop {
        let now = Instant::now();
        let mut next = None;
        active.retain(|(deadline, thread)| {
            let Some(thread) = thread.upgrade() else { return false };
            if now >= *deadline {
                // Retry if expiry fell just before the client entered a blocking call.
                let _ = unsafe { CancelSynchronousIo(HANDLE(thread.as_raw_handle())) };
            }
            let wait = deadline.saturating_duration_since(now).max(POLL);
            next = Some(next.map_or(wait, |current: Duration| current.min(wait)));
            true
        });
        let incoming = match next {
            Some(wait) => clients.recv_timeout(wait),
            None => clients.recv().map_err(|_| mpsc::RecvTimeoutError::Disconnected),
        };
        match incoming {
            Ok(client) => active.push(client),
            Err(mpsc::RecvTimeoutError::Timeout) => (),
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
}

fn serve_client(mut pipe: File, deadline: Instant, handler: &impl Fn(String, &Client) -> String) {
    let mut bytes = Vec::new();
    let mut input = BufReader::new((&pipe).take((LIMIT + 1) as u64));
    if Instant::now() >= deadline || input.read_until(b'\n', &mut bytes).is_err()
        || bytes.is_empty() || Instant::now() >= deadline
    {
        return;
    }
    let reply = if bytes.last() == Some(&b'\n') {
        bytes.pop();
        match String::from_utf8(bytes) {
            Ok(line) => handler(line, &Client { deadline, pipe: &pipe }),
            Err(_) => r#"{"ok":false,"error":"Request must be UTF-8"}"#.into(),
        }
    } else if bytes.len() > LIMIT {
        TOO_LONG.into()
    } else {
        return;
    };
    let handle = HANDLE(pipe.as_raw_handle());
    if Instant::now() < deadline && writeln!(&mut pipe, "{reply}").is_ok() && Instant::now() < deadline {
        let _ = unsafe { FlushFileBuffers(handle) };
    }
    let _ = unsafe { DisconnectNamedPipe(handle) };
}

pub fn ask(line: &str, wait: Duration) -> Option<String> {
    ask_at(&pipe_name()?, line, wait)
}

fn connect(name: &str, wait: Duration) -> Option<File> {
    use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_PIPE_BUSY};

    let name = wide(name);
    let started = Instant::now();
    loop {
        match unsafe {
            CreateFileW(PCWSTR(name.as_ptr()), FILE_GENERIC_READ.0 | FILE_GENERIC_WRITE.0, FILE_SHARE_NONE,
                None, OPEN_EXISTING, FILE_FLAGS_AND_ATTRIBUTES(0), None)
        } {
            Ok(handle) => return Some(unsafe { File::from_raw_handle(handle.0) }),
            Err(e) if e.code() == HRESULT::from_win32(ERROR_FILE_NOT_FOUND.0)
                || e.code() == HRESULT::from_win32(ERROR_PIPE_BUSY.0) => {
                std::thread::sleep(POLL.min(wait.checked_sub(started.elapsed())?));
            }
            Err(_) => return None,
        }
    }
}

fn ask_at(name: &str, line: &str, wait: Duration) -> Option<String> {
    let mut pipe = connect(name, wait)?;
    // A client never needs to send past the byte that makes the request too long.
    let bytes = line.as_bytes();
    pipe.write_all(&bytes[..bytes.len().min(LIMIT + 1)]).ok()?;
    if bytes.len() <= LIMIT {
        pipe.write_all(b"\n").ok()?;
    }
    // Give the handler time to send its timeout reply before treating the connection as lost.
    let started = Instant::now();
    let reply_wait = wait.saturating_add(Duration::from_millis(250));
    let handle = HANDLE(pipe.as_raw_handle());
    let mut reply = Vec::new();
    let mut buf = [0u8; 8192];
    loop {
        let mut available = 0;
        unsafe { PeekNamedPipe(handle, None, 0, None, Some(&mut available), None) }.ok()?;
        if available == 0 {
            std::thread::sleep(POLL.min(reply_wait.checked_sub(started.elapsed())?));
            continue;
        }
        let limit = buf.len().min(available as usize);
        let got = pipe.read(&mut buf[..limit]).ok()?;
        if let Some(end) = buf[..got].iter().position(|&b| b == b'\n') {
            reply.extend_from_slice(&buf[..end]);
            return String::from_utf8(reply).ok();
        }
        reply.extend_from_slice(&buf[..got]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    fn test_name() -> String {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        format!("{}-test-{}-{}", default_name(), std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed))
    }

    #[test]
    fn descriptor_names_only_the_user() {
        assert_eq!(sddl("S-1-5-21-1-2-3-1001"), "D:P(A;;GA;;;S-1-5-21-1-2-3-1001)");
    }

    #[test]
    fn one_request_gets_one_reply() {
        let name = test_name();
        assert!(serve_at(&name, CLIENT_LIMIT, |line, _| {
            assert_eq!(line, r#"{"cmd":"state"}"#);
            r#"{"ok":true}"#.into()
        }));
        assert_eq!(ask_at(&name, r#"{"cmd":"state"}"#, Duration::from_secs(1)).as_deref(), Some(r#"{"ok":true}"#));
    }

    #[test]
    fn the_limit_allows_exactly_4_mib() {
        let name = test_name();
        assert!(serve_at(&name, CLIENT_LIMIT, |line, _| {
            assert_eq!(line.len(), LIMIT);
            r#"{"ok":true}"#.into()
        }));
        let wait = Duration::from_secs(1);
        assert_eq!(ask_at(&name, &"x".repeat(LIMIT + 1), wait).as_deref(), Some(TOO_LONG));
        assert_eq!(ask_at(&name, &"x".repeat(LIMIT), wait).as_deref(), Some(r#"{"ok":true}"#));
    }

    #[test]
    fn a_new_copy_waits_for_the_name_of_the_one_that_is_closing() {
        let name = test_name();
        let mut sd = PSECURITY_DESCRIPTOR::default();
        let text = wide(sddl(&crate::dock::startuser::current_sid().unwrap()));
        unsafe { ConvertStringSecurityDescriptorToSecurityDescriptorW(PCWSTR(text.as_ptr()), SDDL_REVISION_1, &mut sd, None) }.unwrap();
        let old = listener(&wide(&name), &Descriptor(sd.0 as usize), true).expect("the old copy's door");
        assert!(serve_at(&name, CLIENT_LIMIT, |line, _| line));
        std::thread::sleep(Duration::from_millis(500));
        drop(old);
        assert_eq!(ask_at(&name, "are you there", Duration::from_secs(5)).as_deref(), Some("are you there"));
    }

    fn wait_for_disconnect(pipe: &File) {
        let handle = HANDLE(pipe.as_raw_handle());
        let deadline = Instant::now() + Duration::from_secs(3);
        while unsafe { PeekNamedPipe(handle, None, 0, None, None, None) }.is_ok() {
            assert!(Instant::now() < deadline, "server did not drop the client");
            std::thread::sleep(POLL);
        }
    }

    #[test]
    fn a_handler_sees_its_client_leave() {
        let name = test_name();
        let (tx, rx) = mpsc::channel();
        assert!(serve_at(&name, CLIENT_LIMIT, move |line, client| {
            let there = !client.gone();
            let started = Instant::now();
            while !client.gone() && started.elapsed() < Duration::from_secs(5) {
                std::thread::sleep(POLL);
            }
            let _ = tx.send((there, started.elapsed()));
            line
        }));
        let mut client = connect(&name, Duration::from_secs(1)).unwrap();
        client.write_all(b"wait\n").unwrap();
        std::thread::sleep(Duration::from_millis(300));
        drop(client);
        let (there, left_after) = rx.recv_timeout(Duration::from_secs(8)).unwrap();
        assert!(there && left_after > Duration::from_millis(100) && left_after < Duration::from_secs(3), "{there} {left_after:?}");
    }

    #[test]
    fn drops_a_client_that_sends_nothing() {
        let name = test_name();
        let wait = Duration::from_secs(1);
        assert!(serve_at(&name, wait, |line, _| line));
        let idle = connect(&name, wait).unwrap();
        wait_for_disconnect(&idle);
        assert_eq!(ask_at(&name, "still here", wait).as_deref(), Some("still here"));
    }

    #[test]
    fn drops_a_client_that_leaves_its_reply_unread() {
        let name = test_name();
        let wait = Duration::from_secs(1);
        assert!(serve_at(&name, wait, |line, _| line));
        let mut idle = connect(&name, wait).unwrap();
        idle.write_all(b"unread\n").unwrap();
        wait_for_disconnect(&idle);
        assert_eq!(ask_at(&name, "still here", wait).as_deref(), Some("still here"));
    }
}
