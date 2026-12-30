//! Small pieces of the Windows API the daemon needs.

use std::io;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::Path;
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::{LocalFree, FILETIME, WAIT_OBJECT_0};
use windows_sys::Win32::Security::Authorization::{
    ConvertSecurityDescriptorToStringSecurityDescriptorW, ConvertSidToStringSidW,
    ConvertStringSecurityDescriptorToSecurityDescriptorW, GetNamedSecurityInfoW, SetNamedSecurityInfoW, SE_FILE_OBJECT,
};
use windows_sys::Win32::Security::{
    GetSecurityDescriptorDacl, GetTokenInformation, TokenUser, DACL_SECURITY_INFORMATION, OWNER_SECURITY_INFORMATION,
    PROTECTED_DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, TOKEN_QUERY, TOKEN_USER,
};
use windows_sys::Win32::System::Threading::{
    CreateEventW, GetCurrentProcess, GetProcessTimes, OpenEventW, OpenProcess, OpenProcessToken, SetEvent,
    WaitForSingleObject, EVENT_MODIFY_STATE, INFINITE, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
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

/// Text Windows allocated.
unsafe fn take_text(p: *mut u16) -> String {
    let len = (0..).take_while(|&i| *p.add(i) != 0).count();
    let s = String::from_utf16_lossy(std::slice::from_raw_parts(p, len));
    LocalFree(p.cast());
    s
}

fn win32(code: u32) -> io::Result<()> {
    if code == 0 {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(code as i32))
    }
}

/// The current user's id (`S-1-5-21-...`).
fn user_sid() -> io::Result<String> {
    unsafe {
        let mut token = null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return Err(io::Error::last_os_error());
        }
        let token = OwnedHandle::from_raw_handle(token);
        // Room for the struct and the id after it, aligned for the struct.
        let mut buf = [0u64; 32];
        let mut len = 0;
        let size = std::mem::size_of_val(&buf) as u32;
        if GetTokenInformation(token.as_raw_handle(), TokenUser, buf.as_mut_ptr().cast(), size, &mut len) == 0 {
            return Err(io::Error::last_os_error());
        }
        let user = &*buf.as_ptr().cast::<TOKEN_USER>();
        let mut text = null_mut();
        if ConvertSidToStringSidW(user.User.Sid, &mut text) == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(take_text(text))
    }
}

/// A security descriptor as text (SDDL). Frees it.
unsafe fn describe(sd: PSECURITY_DESCRIPTOR) -> io::Result<String> {
    let mut text = null_mut();
    let info = DACL_SECURITY_INFORMATION;
    let ok = ConvertSecurityDescriptorToStringSecurityDescriptorW(sd, 1, info, &mut text, null_mut());
    let err = io::Error::last_os_error();
    LocalFree(sd);
    if ok == 0 {
        return Err(err);
    }
    Ok(take_text(text))
}

/// Who may do what with a file or folder, in Windows' own notation (SDDL).
pub fn access_list(path: &Path) -> io::Result<String> {
    let (name, info) = (wide(&path.to_string_lossy()), DACL_SECURITY_INFORMATION);
    let (mut sd, no) = (null_mut(), null_mut());
    unsafe {
        win32(GetNamedSecurityInfoW(
            name.as_ptr(),
            SE_FILE_OBJECT,
            info,
            null_mut(),
            null_mut(),
            no,
            null_mut(),
            &mut sd,
        ))?;
        describe(sd)
    }
}

fn owner_sid(path: &Path) -> io::Result<String> {
    let (name, info) = (wide(&path.to_string_lossy()), OWNER_SECURITY_INFORMATION);
    let (mut sd, mut owner, mut text, no) = (null_mut(), null_mut(), null_mut(), null_mut());
    unsafe {
        win32(GetNamedSecurityInfoW(
            name.as_ptr(),
            SE_FILE_OBJECT,
            info,
            &mut owner,
            null_mut(),
            no,
            null_mut(),
            &mut sd,
        ))?;
        let ok = ConvertSidToStringSidW(owner, &mut text);
        let err = io::Error::last_os_error();
        LocalFree(sd);
        if ok == 0 {
            return Err(err);
        }
        Ok(take_text(text))
    }
}

fn parse_sddl(text: &str) -> io::Result<PSECURITY_DESCRIPTOR> {
    let (text, mut sd) = (wide(text), null_mut());
    if unsafe { ConvertStringSecurityDescriptorToSecurityDescriptorW(text.as_ptr(), 1, &mut sd, null_mut()) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(sd)
}

/// The access list of `make_private`.
fn private_list(path: &Path) -> io::Result<String> {
    let inherit = if std::fs::symlink_metadata(path)?.is_dir() { "OICI" } else { "" };
    let user = user_sid()?;
    let entries: String = ["SY", "BA", &user].iter().map(|who| format!("(A;{inherit};FA;;;{who})")).collect();
    Ok(format!("D:P{entries}"))
}

/// Whether `make_private` has nothing to do for this file or folder itself.
pub fn is_private(path: &Path) -> io::Result<bool> {
    // Compared as Windows writes it, which has short names for some users.
    let wanted = unsafe { describe(parse_sddl(&private_list(path)?)?)? };
    let list = |s: &str| s.find('(').map(|i| s[i..].to_string());
    let now = access_list(path)?;
    Ok(now.starts_with("D:P") && list(&now) == list(&wanted) && owned_by_us(path)?)
}

/// Whether the owner, who can always change the access list, is the user, SYSTEM or the
/// administrators.
fn owned_by_us(path: &Path) -> io::Result<bool> {
    Ok([user_sid()?.as_str(), "S-1-5-18", "S-1-5-32-544"].contains(&owner_sid(path)?.as_str()))
}

/// Lets only the current user, the system and administrators at a file, or at a folder
/// and everything in it. Fails when it is another user's, who could undo it.
pub fn make_private(path: &Path) -> io::Result<()> {
    if !owned_by_us(path)? {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!("{} belongs to another user", path.display()),
        ));
    }
    let sd = parse_sddl(&private_list(path)?)?;
    unsafe {
        let (mut present, mut defaulted, mut acl) = (0, 0, null_mut());
        let r = if GetSecurityDescriptorDacl(sd, &mut present, &mut acl, &mut defaulted) == 0 {
            Err(io::Error::last_os_error())
        } else {
            let info = DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION;
            let name = wide(&path.to_string_lossy());
            win32(SetNamedSecurityInfoW(name.as_ptr(), SE_FILE_OBJECT, info, null_mut(), null_mut(), acl, null()))
        };
        LocalFree(sd);
        r?;
    }
    // What is in it already may have entries of its own. Links are left alone.
    if std::fs::symlink_metadata(path)?.is_dir() {
        for e in std::fs::read_dir(path)? {
            let e = e?;
            if !e.file_type()?.is_symlink() {
                make_private(&e.path())?;
            }
        }
    }
    Ok(())
}
