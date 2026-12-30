//! Windows API calls of the shell: opening things, the clipboard, other processes.

use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::{CloseHandle, GlobalFree, HANDLE, WAIT_TIMEOUT};
use windows_sys::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, SetClipboardData,
};
use windows_sys::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
use windows_sys::Win32::System::Ole::{CF_HDROP, CF_UNICODETEXT};
use windows_sys::Win32::System::Threading::{
    OpenEventW, OpenProcess, QueryFullProcessImageNameW, SetEvent, WaitForSingleObject, EVENT_MODIFY_STATE,
    PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
};
use windows_sys::Win32::UI::Shell::{DragQueryFileW, ShellExecuteW};
use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

/// Opens a link or a document with its default program. The caller checks what it is:
/// this would also run a program.
pub fn shell_open(target: &str) -> Result<(), String> {
    let (verb, target) = (wide("open"), wide(target));
    let r = unsafe { ShellExecuteW(null_mut(), verb.as_ptr(), target.as_ptr(), null(), null(), SW_SHOWNORMAL) };
    // Up to 32 is an error code.
    if r as usize > 32 {
        Ok(())
    } else {
        Err(format!("Windows could not open it (error {})", r as usize))
    }
}

/// Another program may hold the clipboard for a moment.
fn with_clipboard<T>(f: impl FnOnce() -> Option<T>) -> Option<T> {
    for _ in 0..10 {
        if unsafe { OpenClipboard(null_mut()) } != 0 {
            let r = f();
            unsafe { CloseClipboard() };
            return r;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    None
}

/// Paths of the files copied in Explorer.
pub fn clipboard_files() -> Vec<String> {
    with_clipboard(|| unsafe {
        let drop = GetClipboardData(CF_HDROP as u32);
        if drop.is_null() {
            return None;
        }
        let n = DragQueryFileW(drop, u32::MAX, null_mut(), 0);
        let path = |i| {
            let len = DragQueryFileW(drop, i, null_mut(), 0) as usize;
            let mut buf = vec![0u16; len + 1];
            DragQueryFileW(drop, i, buf.as_mut_ptr(), buf.len() as u32);
            String::from_utf16_lossy(&buf[..len])
        };
        Some((0..n).map(path).collect())
    })
    .unwrap_or_default()
}

pub fn set_clipboard_text(text: &str) -> bool {
    let w = wide(text);
    with_clipboard(|| unsafe {
        let mem = GlobalAlloc(GMEM_MOVEABLE, w.len() * 2);
        if mem.is_null() {
            return None;
        }
        let to = GlobalLock(mem);
        if to.is_null() {
            GlobalFree(mem);
            return None;
        }
        std::ptr::copy_nonoverlapping(w.as_ptr(), to.cast(), w.len());
        GlobalUnlock(mem);
        EmptyClipboard();
        // The clipboard owns the memory once this succeeds.
        if SetClipboardData(CF_UNICODETEXT as u32, mem).is_null() {
            GlobalFree(mem);
            return None;
        }
        Some(())
    })
    .is_some()
}

struct Handle(HANDLE);

impl Drop for Handle {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.0) };
    }
}

fn process(pid: i32) -> Option<Handle> {
    let access = PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE;
    let h = unsafe { OpenProcess(access, 0, u32::try_from(pid).ok().filter(|&p| p > 0)?) };
    (!h.is_null()).then_some(Handle(h))
}

pub fn pid_alive(pid: i32) -> bool {
    process(pid).is_some_and(|h| unsafe { WaitForSingleObject(h.0, 0) } == WAIT_TIMEOUT)
}

/// The file name of a running program.
pub fn program_name(pid: i32) -> Option<String> {
    let h = process(pid)?;
    let mut buf = [0u16; 2048];
    let mut len = buf.len() as u32;
    if unsafe { QueryFullProcessImageNameW(h.0, 0, buf.as_mut_ptr(), &mut len) } == 0 {
        return None;
    }
    String::from_utf16_lossy(&buf[..len as usize]).rsplit('\\').next().map(str::to_string)
}

/// Asks a daemon to stop (Windows has no SIGTERM; `musterd` waits for this event).
pub fn request_stop(pid: i32) {
    let name = wide(&format!("Local\\musterd-stop-{pid}"));
    let h = unsafe { OpenEventW(EVENT_MODIFY_STATE, 0, name.as_ptr()) };
    if !h.is_null() {
        let h = Handle(h);
        unsafe { SetEvent(h.0) };
    }
}
