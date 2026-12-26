use anyhow::Result;
use std::env;
use std::process::{Command, Stdio};
use tracing::info;
#[cfg(windows)]
use tracing::warn;

#[cfg(any(windows, test))]
fn build_wmi_script(exe_str: &str) -> String {
    // Inside PowerShell single-quoted strings, only single quotes are escaped (by doubling).
    // Double quotes inside the WMI CommandLine value itself are escaped as \" for CreateProcess.
    let cmd_escaped = exe_str.replace('"', "\\\"");
    let ps_escaped = cmd_escaped.replace('\'', "''");
    format!(
        "Invoke-CimMethod -ClassName Win32_Process -MethodName Create -Arguments @{{CommandLine = '\"{}\" --daemon'}}",
        ps_escaped
    )
}

#[cfg(windows)]
const DETACHED_PROCESS: u32 = 0x00000008;
#[cfg(windows)]
const CREATE_NEW_PROCESS_GROUP: u32 = 0x00000200;
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x08000000;
#[cfg(windows)]
const CREATE_BREAKAWAY_FROM_JOB: u32 = 0x01000000;

#[cfg(windows)]
fn spawn_windows_wmi_and_fallback(current_exe: &std::path::Path, exe_str: &str) -> Result<()> {
    use std::os::windows::process::CommandExt;

    let wmi_script = build_wmi_script(exe_str);
    let mut ps = Command::new("powershell");
    ps.args(["-NoProfile", "-NonInteractive", "-WindowStyle", "Hidden", "-Command", &wmi_script]);
    ps.stdin(Stdio::null());
    ps.stdout(Stdio::null());
    ps.stderr(Stdio::null());
    ps.creation_flags(DETACHED_PROCESS | CREATE_NO_WINDOW);

    match ps.status() {
        Ok(s) if s.success() => {
            info!("Detached singleton daemon spawned via WMI service.");
            return Ok(());
        }
        Err(e) => {
            warn!("WMI process spawn failed ({}), falling back to standard detached spawn...", e);
        }
        _ => {}
    }

    let mut fallback = Command::new(current_exe);
    fallback.arg("--daemon");
    fallback.stdin(Stdio::null());
    fallback.stdout(Stdio::null());
    fallback.stderr(Stdio::null());
    fallback.creation_flags(DETACHED_PROCESS | CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP);
    fallback.spawn()?;
    info!("Detached singleton daemon spawned via standard detached fallback.");
    Ok(())
}

/// Spawns the agent-guidance daemon as a completely detached background process,
/// fully decoupled from the launching IDE's process tree and Job Object.
pub fn ensure_daemon_running() -> Result<()> {
    let current_exe = env::current_exe()?;
    let exe_str = current_exe.to_string_lossy().to_string();
    info!("Ensuring background singleton daemon is running: {}", exe_str);

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;

        // Attempt 1: Direct spawn with CREATE_BREAKAWAY_FROM_JOB
        let mut cmd = Command::new(&current_exe);
        cmd.arg("--daemon");
        cmd.stdin(Stdio::null());
        cmd.stdout(Stdio::null());
        cmd.stderr(Stdio::null());
        cmd.creation_flags(
            DETACHED_PROCESS
                | CREATE_NEW_PROCESS_GROUP
                | CREATE_NO_WINDOW
                | CREATE_BREAKAWAY_FROM_JOB,
        );

        match cmd.spawn() {
            Ok(_) => {
                info!("Detached singleton daemon spawned with breakaway from IDE job object.");
                return Ok(());
            }
            Err(e) => {
                warn!("Direct breakaway spawn failed ({}), attempting WMI detached spawn...", e);
            }
        }

        // Attempt 2 & 3: WMI Win32_Process.Create + standard detached fallback
        spawn_windows_wmi_and_fallback(&current_exe, &exe_str)
    }

    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        let mut cmd = Command::new(&current_exe);
        cmd.arg("--daemon");
        cmd.stdin(Stdio::null());
        cmd.stdout(Stdio::null());
        cmd.stderr(Stdio::null());
        cmd.process_group(0);
        cmd.spawn()?;
        info!("Detached singleton daemon spawned with independent process group.");
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_build_wmi_script_escapes_quotes() {
        let script = build_wmi_script(r#"C:\O'Brien\My "App"\agent-guidance.exe"#);
        assert!(script.contains(r#"CommandLine = '"C:\O''Brien\My \"App\"\agent-guidance.exe" --daemon'"#));
    }
}
