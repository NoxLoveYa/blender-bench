//! Child processes without a console window, and with their whole tree under control.

use std::ffi::c_void;
use std::io;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::os::windows::process::CommandExt;
use std::process::{Child, Command, ExitStatus};
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use crate::Result;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const CREATE_SUSPENDED: u32 = 0x0000_0004;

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
    started: Duration,
}

impl Tree {
    pub fn spawn(command: &mut Command) -> io::Result<Self> {
        Self::spawn_in(Job::new(None)?, command)
    }

    /// As `spawn`, at idle priority with all that it starts, and with `memory` bytes between them at most.
    pub fn spawn_idle(command: &mut Command, memory: usize) -> io::Result<Self> {
        Self::spawn_in(Job::new(Some(memory))?, command)
    }

    fn spawn_in(job: Job, command: &mut Command) -> io::Result<Self> {
        let started = awake();
        // Suspended, so that it can start nothing before it is in the job.
        let mut child = command
            .creation_flags(CREATE_NO_WINDOW | CREATE_SUSPENDED)
            .spawn()?;
        if let Err(e) = job.add(&child).and_then(|()| resume(child.id())) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(e);
        }
        Ok(Self {
            child,
            job,
            started,
        })
    }

    /// Waits for the process. Whatever way it ends, nothing of its tree runs after the call. Also gives how long it
    /// ran; that and `limit` do not count the time the PC slept.
    pub fn wait(self, limit: Duration, stop: &AtomicBool) -> io::Result<(Ended, Duration)> {
        self.watch(limit, stop, |_| {})
    }

    /// `wait`, with a `look` many times a second while it runs, and once more when it has ended by itself. `look` is
    /// told whether the process is still at work: not ended, not stopped and within its limit.
    pub fn watch(
        mut self,
        limit: Duration,
        stop: &AtomicBool,
        mut look: impl FnMut(bool),
    ) -> io::Result<(Ended, Duration)> {
        let (ended, ran) = loop {
            let status = self.child.try_wait()?;
            let is_in_time = awake().saturating_sub(self.started) < limit;
            look(status.is_none() && !stop.load(Ordering::SeqCst) && is_in_time);
            let ran = awake().saturating_sub(self.started);
            if let Some(status) = status {
                break (Ended::Exit(status), ran);
            }
            if stop.load(Ordering::SeqCst) {
                break (Ended::Stopped, ran);
            }
            if ran >= limit {
                break (Ended::TimedOut, ran);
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
        Ok((ended, ran))
    }
}

/// The time since the start of the PC without its sleep, which `Instant` counts too.
fn awake() -> Duration {
    let mut ticks = 0;
    // SAFETY: it writes one `u64`, of 100 ns each.
    unsafe { QueryUnbiasedInterruptTime(&mut ticks) };
    Duration::from_nanos(ticks * 100)
}

/// Lets a process that was created suspended run. `std` keeps no handle of its thread, so it is looked up.
fn resume(process: u32) -> io::Result<()> {
    // SAFETY: the handle is checked and then owned, which closes it.
    let snapshot = unsafe { owned(CreateToolhelp32Snapshot(SNAP_THREADS, 0)) }?;
    let mut entry = ThreadEntry {
        size: size_of::<ThreadEntry>() as u32,
        ..ThreadEntry::default()
    };
    let mut resumed = false;
    // SAFETY: `entry` has the layout of THREADENTRY32 and says its size.
    let mut more = unsafe { Thread32First(snapshot.as_raw_handle(), &mut entry) };
    while more != 0 {
        if entry.process == process {
            // SAFETY: as above.
            let thread = unsafe { owned(OpenThread(THREAD_SUSPEND_RESUME, 0, entry.thread)) }?;
            // SAFETY: the handle is open.
            if unsafe { ResumeThread(thread.as_raw_handle()) } == u32::MAX {
                return Err(io::Error::last_os_error());
            }
            resumed = true;
        }
        // SAFETY: as for `Thread32First`.
        more = unsafe { Thread32Next(snapshot.as_raw_handle(), &mut entry) };
    }
    if resumed {
        Ok(())
    } else {
        Err(io::Error::other("the new process has no thread to resume"))
    }
}

/// # Safety
/// `handle` is null, -1 or a handle that nothing else closes.
unsafe fn owned(handle: *mut c_void) -> io::Result<OwnedHandle> {
    if handle.is_null() || handle as isize == -1 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the caller vouches for it.
    Ok(unsafe { OwnedHandle::from_raw_handle(handle) })
}

#[repr(C)]
#[derive(Default)]
struct ThreadEntry {
    size: u32,
    usage: u32,
    thread: u32,
    process: u32,
    priorities: [i32; 2],
    flags: u32,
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
const LIMIT_PRIORITY_CLASS: u32 = 0x20;
const LIMIT_JOB_MEMORY: u32 = 0x200;
const IDLE_PRIORITY_CLASS: u32 = 0x40;
/// `TH32CS_SNAPTHREAD`.
const SNAP_THREADS: u32 = 0x4;
const THREAD_SUSPEND_RESUME: u32 = 0x2;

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
    fn CreateToolhelp32Snapshot(flags: u32, process: u32) -> *mut c_void;
    fn Thread32First(snapshot: *mut c_void, entry: *mut ThreadEntry) -> i32;
    fn Thread32Next(snapshot: *mut c_void, entry: *mut ThreadEntry) -> i32;
    fn OpenThread(access: u32, inherit: i32, id: u32) -> *mut c_void;
    fn ResumeThread(thread: *mut c_void) -> u32;
    fn QueryUnbiasedInterruptTime(time: *mut u64) -> i32;
}

struct Job(*mut c_void);

impl Job {
    /// With `idle`, at idle priority and with that much memory at most.
    fn new(idle: Option<usize>) -> io::Result<Self> {
        // SAFETY: no attributes and no name; the handle is checked and owned by `Job`.
        let handle = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
        if handle.is_null() {
            return Err(io::Error::last_os_error());
        }
        let job = Self(handle);
        let mut limits = ExtendedLimits::default();
        limits.basic.flags = KILL_ON_JOB_CLOSE;
        if let Some(memory) = idle {
            limits.basic.flags |= LIMIT_PRIORITY_CLASS | LIMIT_JOB_MEMORY;
            limits.basic.priority_class = IDLE_PRIORITY_CLASS;
            limits.job_memory = memory;
        }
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

#[cfg(test)]
mod tests {
    use std::process::Stdio;
    use std::sync::mpsc;

    use super::*;

    #[test]
    fn what_a_child_starts_at_once_ends_with_the_tree() {
        // `cmd` starts a ping of a minute and ends; the ping holds the pipe for as long as it lives.
        let mut command = Command::new("cmd");
        command
            .args(["/c", "start", "/b", "ping", "-n", "60", "127.0.0.1"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        let mut tree = Tree::spawn(&mut command).unwrap();
        let mut pipe = tree.child.stdout.take().unwrap();
        let mut looks = Vec::new();
        let stop = AtomicBool::new(false);
        tree.watch(Duration::from_secs(30), &stop, |at_work| {
            looks.push(at_work)
        })
        .unwrap();
        // One more look once it has ended, which is told that it has.
        assert_eq!(looks.last(), Some(&false));
        let (send, closed) = mpsc::channel();
        thread::spawn(move || send.send(io::copy(&mut pipe, &mut io::sink()).is_ok()));
        assert_eq!(closed.recv_timeout(Duration::from_secs(20)), Ok(true));
    }

    #[test]
    fn a_look_at_one_that_is_stopped_is_told_so() {
        let mut command = Command::new("ping");
        command
            .args(["-n", "60", "127.0.0.1"])
            .stdout(Stdio::null());
        let tree = Tree::spawn(&mut command).unwrap();
        let mut looks = Vec::new();
        let stop = AtomicBool::new(true);
        tree.watch(Duration::from_secs(30), &stop, |at_work| {
            looks.push(at_work)
        })
        .unwrap();
        assert_eq!(looks, [false]);
    }
}
