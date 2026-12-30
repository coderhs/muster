//! A Windows pseudo-console and the processes in it.

use std::ffi::c_void;
use std::fs::File;
use std::io;
use std::mem::{size_of, zeroed};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::ptr::{null, null_mut};
use std::sync::Mutex;

use windows_sys::Win32::Foundation::{HANDLE, WAIT_OBJECT_0};
use windows_sys::Win32::System::Console::{ClosePseudoConsole, CreatePseudoConsole, ResizePseudoConsole, COORD, HPCON};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation, SetInformationJobObject,
    TerminateJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_BREAKAWAY_OK,
};
use windows_sys::Win32::System::Pipes::CreatePipe;
use windows_sys::Win32::System::Threading::{
    CreateProcessW, DeleteProcThreadAttributeList, GetExitCodeProcess, InitializeProcThreadAttributeList, ResumeThread,
    TerminateProcess, UpdateProcThreadAttribute, WaitForSingleObject, CREATE_SUSPENDED, CREATE_UNICODE_ENVIRONMENT,
    EXTENDED_STARTUPINFO_PRESENT, INFINITE, PROCESS_INFORMATION, PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE,
    STARTF_USESTDHANDLES, STARTUPINFOEXW,
};

use crate::win::wide;

fn check(ok: i32) -> io::Result<()> {
    if ok == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

fn coord(cols: u16, rows: u16) -> COORD {
    COORD { X: cols.min(i16::MAX as u16) as i16, Y: rows.min(i16::MAX as u16) as i16 }
}

fn pipe() -> io::Result<(OwnedHandle, OwnedHandle)> {
    let (mut r, mut w): (HANDLE, HANDLE) = (null_mut(), null_mut());
    check(unsafe { CreatePipe(&mut r, &mut w, null(), 0) })?;
    Ok(unsafe { (OwnedHandle::from_raw_handle(r), OwnedHandle::from_raw_handle(w)) })
}

pub struct ConPty {
    /// `None` once closed.
    hpc: Mutex<Option<HPCON>>,
    /// Everything started in the console, so that killing a session leaves nothing.
    job: OwnedHandle,
}

pub struct Process {
    handle: OwnedHandle,
    pub pid: u32,
}

impl ConPty {
    /// A console of this size, with the ends to write input to and read output from.
    pub fn new(cols: u16, rows: u16) -> io::Result<(ConPty, File, File)> {
        let (in_r, in_w) = pipe()?;
        let (out_r, out_w) = pipe()?;
        let mut hpc: HPCON = unsafe { zeroed() };
        let hr =
            unsafe { CreatePseudoConsole(coord(cols, rows), in_r.as_raw_handle(), out_w.as_raw_handle(), 0, &mut hpc) };
        if hr < 0 {
            return Err(io::Error::from_raw_os_error(hr));
        }
        let job = unsafe { CreateJobObjectW(null(), null()) };
        if job.is_null() {
            let e = io::Error::last_os_error();
            unsafe { ClosePseudoConsole(hpc) };
            return Err(e);
        }
        let job = unsafe { OwnedHandle::from_raw_handle(job) };
        let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { zeroed() };
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_BREAKAWAY_OK;
        unsafe {
            SetInformationJobObject(
                job.as_raw_handle(),
                JobObjectExtendedLimitInformation,
                (&raw const limits).cast(),
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            );
        }
        Ok((ConPty { hpc: Mutex::new(Some(hpc)), job }, File::from(in_w), File::from(out_r)))
    }

    pub fn resize(&self, cols: u16, rows: u16) {
        if let Some(hpc) = *self.hpc.lock().unwrap() {
            unsafe { ResizePseudoConsole(hpc, coord(cols, rows)) };
        }
    }

    /// Closes the console: what still runs in it is told so and ends, and the output
    /// comes to its end. The output must be read meanwhile.
    pub fn close(&self) {
        let hpc = self.hpc.lock().unwrap().take();
        if let Some(hpc) = hpc {
            unsafe { ClosePseudoConsole(hpc) };
        }
    }

    /// Ends every process started in the console, at once.
    pub fn terminate(&self) {
        unsafe { TerminateJobObject(self.job.as_raw_handle(), 1) };
    }

    /// Starts a program in the console with exactly the environment `env`.
    pub fn spawn(&self, command_line: &str, cwd: &str, env: &[(String, String)]) -> io::Result<Process> {
        let hpc = self.hpc.lock().unwrap();
        let Some(hpc) = *hpc else { return Err(io::Error::other("the console is closed")) };
        let mut size = 0usize;
        unsafe { InitializeProcThreadAttributeList(null_mut(), 1, 0, &mut size) };
        let mut list = vec![0u64; size.div_ceil(8)];
        let attrs = list.as_mut_ptr().cast();
        check(unsafe { InitializeProcThreadAttributeList(attrs, 1, 0, &mut size) })?;
        let mut line = wide(command_line);
        let cwd = wide(cwd);
        let block = env_block(env);
        let mut si: STARTUPINFOEXW = unsafe { zeroed() };
        si.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
        // Empty handles: the program must use the console, not what this process was
        // started with.
        si.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
        si.lpAttributeList = attrs;
        let mut pi: PROCESS_INFORMATION = unsafe { zeroed() };
        let res = unsafe {
            check(UpdateProcThreadAttribute(
                attrs,
                0,
                PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE as usize,
                hpc as *const c_void,
                size_of::<HPCON>(),
                null_mut(),
                null_mut(),
            ))
            .and_then(|()| {
                check(CreateProcessW(
                    null(),
                    line.as_mut_ptr(),
                    null(),
                    null(),
                    0,
                    EXTENDED_STARTUPINFO_PRESENT | CREATE_UNICODE_ENVIRONMENT | CREATE_SUSPENDED,
                    block.as_ptr().cast(),
                    cwd.as_ptr(),
                    &si.StartupInfo,
                    &mut pi,
                ))
            })
        };
        unsafe { DeleteProcThreadAttributeList(attrs) };
        res?;
        let (process, thread) =
            unsafe { (OwnedHandle::from_raw_handle(pi.hProcess), OwnedHandle::from_raw_handle(pi.hThread)) };
        unsafe {
            // In the job before it runs, so that no child of it can slip out.
            if let Err(e) = check(AssignProcessToJobObject(self.job.as_raw_handle(), process.as_raw_handle())) {
                TerminateProcess(process.as_raw_handle(), 1);
                return Err(e);
            }
            ResumeThread(thread.as_raw_handle());
        }
        Ok(Process { handle: process, pid: pi.dwProcessId })
    }
}

impl Process {
    /// Waits for the program and returns its exit code. A program ended by Ctrl+C gives
    /// 130, as in a Unix shell.
    pub fn wait(&self) -> i32 {
        const CONTROL_C_EXIT: u32 = 0xC000_013A;
        let mut code = 0u32;
        unsafe {
            if WaitForSingleObject(self.handle.as_raw_handle(), INFINITE) != WAIT_OBJECT_0 {
                return 1;
            }
            GetExitCodeProcess(self.handle.as_raw_handle(), &mut code);
        }
        if code == CONTROL_C_EXIT {
            130
        } else {
            code as i32
        }
    }
}

/// `NAME=value` strings, sorted by name as Windows expects, each ended by a NUL.
fn env_block(env: &[(String, String)]) -> Vec<u16> {
    let mut vars: Vec<&(String, String)> = env.iter().collect();
    vars.sort_by_key(|(k, _)| k.to_uppercase());
    let mut out = Vec::new();
    for (k, v) in vars {
        out.extend(k.encode_utf16().chain([b'=' as u16]).chain(v.encode_utf16()).filter(|&c| c != 0));
        out.push(0);
    }
    if out.is_empty() {
        out.push(0);
    }
    out.push(0);
    out
}
