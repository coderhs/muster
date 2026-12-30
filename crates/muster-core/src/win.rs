//! Small pieces of the Windows API the daemon needs.

use std::io;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::ptr::null;

use windows_sys::Win32::Foundation::{FILETIME, WAIT_OBJECT_0};
use windows_sys::Win32::System::Threading::{
    CreateEventW, GetProcessTimes, OpenEventW, OpenProcess, SetEvent, WaitForSingleObject, EVENT_MODIFY_STATE,
    INFINITE, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
};

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

/// 100 ns units since 1601.
pub(crate) fn ticks(t: FILETIME) -> u64 {
    ((t.dwHighDateTime as u64) << 32) | t.dwLowDateTime as u64
}

/// Creation time and CPU time (kernel and user) of a process, in 100 ns units.
pub(crate) fn times(process: &OwnedHandle) -> Option<(u64, u64)> {
    let z = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
    let (mut created, mut exited, mut kernel, mut user) = (z, z, z, z);
    let ok =
        unsafe { GetProcessTimes(process.as_raw_handle(), &mut created, &mut exited, &mut kernel, &mut user) } != 0;
    ok.then(|| (ticks(created), ticks(kernel) + ticks(user)))
}

/// A handle to a running process (one that ended may still have an entry).
pub(crate) fn open(pid: u32) -> Option<OwnedHandle> {
    let h = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE, 0, pid) };
    if h.is_null() {
        return None;
    }
    let h = unsafe { OwnedHandle::from_raw_handle(h) };
    (unsafe { WaitForSingleObject(h.as_raw_handle(), 0) } != WAIT_OBJECT_0).then_some(h)
}

/// When the running process `pid` was created. With the pid this names one process:
/// Windows reuses pids quickly.
pub fn created(pid: u32) -> Option<u64> {
    times(&open(pid)?).map(|t| t.0)
}

/// Blocks until another process asks this one to stop. Windows has no SIGTERM; the app
/// sets the event `Local\musterd-stop-<pid>` instead.
pub fn wait_for_stop() -> io::Result<()> {
    let name = wide(&format!("Local\\musterd-stop-{}", std::process::id()));
    let h = unsafe { CreateEventW(null(), 1, 0, name.as_ptr()) };
    if h.is_null() {
        return Err(io::Error::last_os_error());
    }
    let h = unsafe { OwnedHandle::from_raw_handle(h) };
    unsafe { WaitForSingleObject(h.as_raw_handle(), INFINITE) };
    Ok(())
}

/// Asks the daemon `pid` to stop; false when no such daemon waits for it.
pub fn request_stop(pid: u32) -> bool {
    let name = wide(&format!("Local\\musterd-stop-{pid}"));
    let h = unsafe { OpenEventW(EVENT_MODIFY_STATE, 0, name.as_ptr()) };
    if h.is_null() {
        return false;
    }
    let h = unsafe { OwnedHandle::from_raw_handle(h) };
    unsafe { SetEvent(h.as_raw_handle()) != 0 }
}
