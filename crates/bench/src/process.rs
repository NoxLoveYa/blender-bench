//! Child processes without a console window, and with their whole tree under control.

use std::ffi::c_void;
use std::io;
use std::os::windows::io::AsRawHandle;
use std::os::windows::process::CommandExt;
use std::process::{Child, Command, ExitStatus};
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use crate::Result;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Runs a short helper to its end and gives its output.
pub fn output(command: &mut Command) -> Result<String> {
    let name = command.get_program().to_string_lossy().into_owned();
    let output = command
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| format!("{name}: {e}"))?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    } else {
        let error = String::from_utf8_lossy(&output.stderr);
        Err(format!("{name}: {}", error.trim()))
    }
}

pub enum Ended {
    Exit(ExitStatus),
    TimedOut,
    Stopped,
}

/// A process and all that it starts, in a Windows job object. They end when this is dropped, also when the app
/// dies, and no process that is not of this tree is ever touched.
pub struct Tree {
    child: Child,
    job: Job,
}

impl Tree {
    pub fn spawn(command: &mut Command) -> io::Result<Self> {
        let job = Job::new()?;
        let mut child = command.creation_flags(CREATE_NO_WINDOW).spawn()?;
        if let Err(e) = job.add(&child) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(e);
        }
        Ok(Self { child, job })
    }

    /// Waits for the process. Whatever way it ends, nothing of its tree runs after the call.
    pub fn wait(mut self, limit: Duration, stop: &AtomicBool) -> io::Result<Ended> {
        let start = Instant::now();
        let ended = loop {
            if let Some(status) = self.child.try_wait()? {
                break Ended::Exit(status);
            }
            if stop.load(Ordering::SeqCst) {
                break Ended::Stopped;
            }
            if start.elapsed() >= limit {
                break Ended::TimedOut;
            }
            thread::sleep(Duration::from_millis(100));
        };
        self.job.end();
        self.child.wait()?;
        // The others of the tree die a moment later, and until then they hold their files and folders.
        let end = Instant::now() + Duration::from_secs(30);
        while self.job.active()? > 0 && Instant::now() < end {
            thread::sleep(Duration::from_millis(20));
        }
        Ok(ended)
    }
}

#[repr(C)]
#[derive(Default)]
struct Accounting {
    times: [i64; 4],
    page_faults: u32,
    processes: u32,
    active_processes: u32,
    terminated_processes: u32,
}

#[repr(C)]
#[derive(Default)]
struct BasicLimits {
    process_time: i64,
    job_time: i64,
    flags: u32,
    minimum_working_set: usize,
    maximum_working_set: usize,
    active_processes: u32,
    affinity: usize,
    priority_class: u32,
    scheduling_class: u32,
}

#[repr(C)]
#[derive(Default)]
struct ExtendedLimits {
    basic: BasicLimits,
    io_counters: [u64; 6],
    process_memory: usize,
    job_memory: usize,
    peak_process_memory: usize,
    peak_job_memory: usize,
}

const BASIC_ACCOUNTING_INFORMATION: i32 = 1;
const EXTENDED_LIMIT_INFORMATION: i32 = 9;
const KILL_ON_JOB_CLOSE: u32 = 0x2000;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn CreateJobObjectW(attributes: *const c_void, name: *const u16) -> *mut c_void;
    fn SetInformationJobObject(
        job: *mut c_void,
        class: i32,
        info: *const c_void,
        length: u32,
    ) -> i32;
    fn AssignProcessToJobObject(job: *mut c_void, process: *mut c_void) -> i32;
    fn QueryInformationJobObject(
        job: *mut c_void,
        class: i32,
        info: *mut c_void,
        length: u32,
        returned: *mut u32,
    ) -> i32;
    fn TerminateJobObject(job: *mut c_void, exit_code: u32) -> i32;
    fn CloseHandle(handle: *mut c_void) -> i32;
}

struct Job(*mut c_void);

impl Job {
    fn new() -> io::Result<Self> {
        // SAFETY: no attributes and no name; the handle is checked and owned by `Job`.
        let handle = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
        if handle.is_null() {
            return Err(io::Error::last_os_error());
        }
        let job = Self(handle);
        let mut limits = ExtendedLimits::default();
        limits.basic.flags = KILL_ON_JOB_CLOSE;
        // SAFETY: `limits` has the layout of JOBOBJECT_EXTENDED_LIMIT_INFORMATION and its length is passed.
        let set = unsafe {
            SetInformationJobObject(
                job.0,
                EXTENDED_LIMIT_INFORMATION,
                (&raw const limits).cast(),
                size_of::<ExtendedLimits>() as u32,
            )
        };
        if set == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(job)
    }

    fn add(&self, child: &Child) -> io::Result<()> {
        // SAFETY: both handles are open for as long as their owners live.
        if unsafe { AssignProcessToJobObject(self.0, child.as_raw_handle()) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    fn active(&self) -> io::Result<u32> {
        let mut accounting = Accounting::default();
        // SAFETY: `accounting` has the layout of JOBOBJECT_BASIC_ACCOUNTING_INFORMATION and its length is passed.
        let got = unsafe {
            QueryInformationJobObject(
                self.0,
                BASIC_ACCOUNTING_INFORMATION,
                (&raw mut accounting).cast(),
                size_of::<Accounting>() as u32,
                std::ptr::null_mut(),
            )
        };
        if got == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(accounting.active_processes)
    }

    fn end(&self) {
        // SAFETY: the handle is open.
        unsafe { TerminateJobObject(self.0, 1) };
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        // SAFETY: the handle is ours and is closed once. Closing the last one ends the processes.
        unsafe { CloseHandle(self.0) };
    }
}
