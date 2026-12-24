//! Starts a process that nothing of the caller holds: no job object, no process tree, no console and no handle.
//! Windows makes it through WMI (`Win32_Process`), with the user's own environment, so that a build is the same
//! whoever asked for it: what an agent's shell adds (`ANTHROPIC_*`, `CLAUDE*`, `OPENCODE*`) stays behind.

use std::env;
use std::ffi::{OsString, c_void};
use std::fmt::Write as _;
use std::io::{self, Write as _};
use std::os::windows::ffi::OsStringExt;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde_json::json;

use crate::Result;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// What a caller can set for the process it starts, besides the user's own environment.
fn passed_on(name: &str) -> bool {
    let name = name.to_ascii_uppercase();
    name.starts_with("BENCH_") || name == "BLENDER_EXE" || name == "BLENDER_BENCH_ROOT"
}

/// `CreateFlags = 8` is `DETACHED_PROCESS`.
const SCRIPT: &str = "$ErrorActionPreference = 'Stop'; $ProgressPreference = 'SilentlyContinue'; \
$in = [Console]::In.ReadToEnd() | ConvertFrom-Json; \
$startup = New-CimInstance -ClientOnly -ClassName Win32_ProcessStartup \
-Property @{ CreateFlags = [uint32]8; EnvironmentVariables = [string[]]$in.env }; \
$made = Invoke-CimMethod -ClassName Win32_Process -MethodName Create \
-Arguments @{ CommandLine = $in.line; CurrentDirectory = $in.dir; ProcessStartupInformation = $startup }; \
[Console]::Out.Write(('{0} {1}' -f $made.ReturnValue, $made.ProcessId))";

/// Starts `program` and gives its process id. `environment` goes on top of what the caller passes on.
pub fn launch(program: &Path, args: &[&str], environment: &[(&str, &str)]) -> Result<u32> {
    let failed = |why: String| format!("{} did not start: {why}", program.display());
    let mut variables = user_environment().map_err(|e| failed(format!("no environment: {e}")))?;
    let own = env::vars_os().filter_map(|(name, value)| {
        let name = name.into_string().ok()?;
        passed_on(&name).then(|| (name, value.to_string_lossy().into_owned()))
    });
    let added = environment
        .iter()
        .map(|(name, value)| ((*name).to_string(), (*value).to_string()));
    for (name, value) in own.chain(added) {
        variables.retain(|(old, _)| !old.eq_ignore_ascii_case(&name));
        variables.push((name, value));
    }

    let line = std::iter::once(program.to_string_lossy().as_ref())
        .chain(args.iter().copied())
        .map(quote)
        .collect::<Vec<_>>()
        .join(" ");
    let folder = program.parent().unwrap_or(Path::new("."));
    let request = json!({
        "line": line,
        "dir": folder.to_string_lossy(),
        "env": variables.iter().map(|(name, value)| format!("{name}={value}")).collect::<Vec<_>>(),
    });

    let system =
        env::var_os("SystemRoot").map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from);
    let mut child = Command::new(system.join(r"System32\WindowsPowerShell\v1.0\powershell.exe"))
        .args(["-NoProfile", "-NonInteractive", "-Command", SCRIPT])
        // Not the caller's: a PowerShell 7 caller's module path breaks Windows PowerShell.
        .env_clear()
        .envs(variables.iter().map(|(name, value)| (name, value)))
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| failed(format!("PowerShell: {e}")))?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(ascii(&request.to_string()).as_bytes())
            .map_err(|e| failed(format!("PowerShell: {e}")))?;
    }
    let done = child
        .wait_with_output()
        .map_err(|e| failed(format!("PowerShell: {e}")))?;
    let said = String::from_utf8_lossy(&done.stdout);
    match said.trim().split_once(' ') {
        Some(("0", pid)) => pid.parse().map_err(|_| failed(format!("WMI said {said}"))),
        Some((code, _)) => Err(failed(format!("Win32_Process.Create returned {code}"))),
        None => {
            let error = String::from_utf8_lossy(&done.stderr);
            Err(failed(format!(
                "WMI: {}",
                error.trim().chars().take(600).collect::<String>()
            )))
        }
    }
}

/// JSON with all but ASCII escaped, so that no code page can change it on the way.
pub fn ascii(json: &str) -> String {
    let mut out = String::with_capacity(json.len());
    for c in json.chars() {
        if c.is_ascii() {
            out.push(c);
        } else {
            for unit in c.encode_utf16(&mut [0; 2]) {
                let _ = write!(out, "\\u{unit:04x}");
            }
        }
    }
    out
}

/// One argument of a Windows command line.
fn quote(argument: &str) -> String {
    if !argument.is_empty() && !argument.contains([' ', '\t', '"']) {
        return argument.into();
    }
    let mut out = String::from("\"");
    let mut backslashes = 0;
    for c in argument.chars() {
        if c == '"' {
            // Those before a quote are doubled, and the quote gets one more.
            out.extend(std::iter::repeat_n('\\', backslashes + 1));
        }
        backslashes = if c == '\\' { backslashes + 1 } else { 0 };
        out.push(c);
    }
    out.extend(std::iter::repeat_n('\\', backslashes));
    out.push('"');
    out
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetCurrentProcess() -> *mut c_void;
    fn CloseHandle(handle: *mut c_void) -> i32;
}

#[link(name = "advapi32")]
unsafe extern "system" {
    fn OpenProcessToken(process: *mut c_void, access: u32, token: *mut *mut c_void) -> i32;
}

#[link(name = "userenv")]
unsafe extern "system" {
    fn CreateEnvironmentBlock(block: *mut *mut u16, token: *mut c_void, inherit: i32) -> i32;
    fn DestroyEnvironmentBlock(block: *mut u16) -> i32;
}

/// `TOKEN_QUERY | TOKEN_IMPERSONATE | TOKEN_DUPLICATE`.
const TOKEN_ACCESS: u32 = 0x0008 | 0x0004 | 0x0002;

/// The environment a program gets when the user starts it: the system's and the user's variables, nothing of
/// this process.
fn user_environment() -> io::Result<Vec<(String, String)>> {
    let mut token = std::ptr::null_mut();
    // SAFETY: the handle of this process needs no closing; `token` is checked and closed below.
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_ACCESS, &mut token) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let mut block = std::ptr::null_mut();
    // SAFETY: `token` is open; `block` is checked and destroyed below.
    let made = unsafe { CreateEnvironmentBlock(&mut block, token, 0) };
    let error = io::Error::last_os_error();
    // SAFETY: the handle is ours and is closed once.
    unsafe { CloseHandle(token) };
    if made == 0 {
        return Err(error);
    }
    let mut variables = Vec::new();
    let mut at = block;
    // SAFETY: the block is `NAME=value` strings, each ending in 0, with an empty one at the end.
    unsafe {
        while *at != 0 {
            let mut length = 0;
            while *at.add(length) != 0 {
                length += 1;
            }
            let entry = OsString::from_wide(std::slice::from_raw_parts(at, length));
            // Those starting with `=` are the current folders of drives.
            if let Some((name, value)) = entry.to_string_lossy().split_once('=')
                && !name.is_empty()
            {
                variables.push((name.to_string(), value.to_string()));
            }
            at = at.add(length + 1);
        }
        DestroyEnvironmentBlock(block);
    }
    Ok(variables)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arguments_are_quoted_as_windows_reads_them() {
        assert_eq!(quote("plain"), "plain");
        assert_eq!(quote(r"C:\a b\"), r#""C:\a b\\""#);
        assert_eq!(quote(""), r#""""#);
        assert_eq!(quote(r#"say "hi""#), r#""say \"hi\"""#);
        assert_eq!(ascii("é😀"), r"\u00e9\ud83d\ude00");
    }

    #[test]
    fn the_user_environment_has_none_of_this_process() {
        // Cargo sets this for every test; no user has it.
        assert!(env::var_os("CARGO_MANIFEST_DIR").is_some());
        let names: Vec<String> = user_environment()
            .unwrap()
            .into_iter()
            .map(|(name, _)| name.to_ascii_uppercase())
            .collect();
        assert!(names.iter().any(|n| n == "SYSTEMROOT"));
        assert!(names.iter().any(|n| n == "LOCALAPPDATA"));
        assert!(!names.iter().any(|n| n == "CARGO_MANIFEST_DIR"));
    }
}
