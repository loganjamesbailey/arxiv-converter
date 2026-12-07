//! External TeX tools. The real toolchain shells out without a shell, with a
//! timeout and a cap on captured logs. Tests supply their own [`Toolchain`].

use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use crate::error::Error;

const LOG_TAIL_BYTES: usize = 32 * 1024;
const MAX_TOOL_OUTPUT_BYTES: u64 = 32 * 1024 * 1024;

/// Programs the packager needs while building the `.bbl` and PDF figures.
pub trait Toolchain {
    fn run(&self, program: &str, args: &[String], cwd: &Path) -> Result<(), Error>;
}

/// `pdflatex`, `bibtex`, and `epstopdf` from `PATH`.
#[derive(Debug, Clone)]
pub struct SystemToolchain {
    timeout: Duration,
}

impl SystemToolchain {
    pub fn new() -> Self {
        Self {
            timeout: Duration::from_secs(180),
        }
    }

    pub fn with_timeout(timeout: Duration) -> Self {
        Self { timeout }
    }
}

impl Default for SystemToolchain {
    fn default() -> Self {
        Self::new()
    }
}

impl Toolchain for SystemToolchain {
    fn run(&self, program: &str, args: &[String], cwd: &Path) -> Result<(), Error> {
        let output = run_command(program, args, cwd, self.timeout)?;
        if output.timed_out {
            return Err(Error::ToolFailed {
                tool: program.to_string(),
                detail: format!(
                    "timed out after {}s\n{}",
                    self.timeout.as_secs(),
                    output.tail()
                ),
            });
        }
        if output.too_much_output {
            return Err(Error::ToolFailed {
                tool: program.to_string(),
                detail: format!("produced more than {MAX_TOOL_OUTPUT_BYTES} bytes of output"),
            });
        }
        if !output.status_ok {
            return Err(Error::ToolFailed {
                tool: program.to_string(),
                detail: format!("exit status {}\n{}", output.status_code, output.tail()),
            });
        }
        Ok(())
    }
}

struct CommandOutput {
    status_ok: bool,
    status_code: String,
    timed_out: bool,
    too_much_output: bool,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
}

impl CommandOutput {
    fn tail(&self) -> String {
        let mut combined = Vec::new();
        if !self.stderr.is_empty() {
            combined.extend_from_slice(&self.stderr);
        }
        if !self.stdout.is_empty() {
            if !combined.is_empty() {
                combined.extend_from_slice(b"\n");
            }
            combined.extend_from_slice(&self.stdout);
        }
        let text = String::from_utf8_lossy(&combined);
        text.trim().to_string()
    }
}

fn run_command(
    program: &str,
    args: &[String],
    cwd: &Path,
    timeout: Duration,
) -> Result<CommandOutput, Error> {
    let mut child = Command::new(program)
        .args(args)
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|err| {
            if err.kind() == std::io::ErrorKind::NotFound {
                Error::ToolMissing {
                    tool: program.to_string(),
                }
            } else {
                Error::io(cwd, err)
            }
        })?;

    let stdout = child.stdout.take().ok_or_else(|| Error::Usage {
        message: format!("failed to capture {program} stdout"),
    })?;
    let stderr = child.stderr.take().ok_or_else(|| Error::Usage {
        message: format!("failed to capture {program} stderr"),
    })?;

    let too_much = Arc::new(AtomicBool::new(false));
    let stdout_handle = spawn_reader(stdout, Arc::clone(&too_much));
    let stderr_handle = spawn_reader(stderr, Arc::clone(&too_much));

    let started = Instant::now();
    let status = loop {
        if too_much.load(Ordering::Relaxed) {
            let _ = child.kill();
            let _ = child.wait();
            break None;
        }
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) => {
                if started.elapsed() > timeout {
                    let _ = child.kill();
                    let _ = child.wait();
                    break None;
                }
                thread::sleep(Duration::from_millis(20));
            }
            Err(err) => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = stdout_handle.join();
                let _ = stderr_handle.join();
                return Err(Error::io(cwd, err));
            }
        }
    };

    let stdout_bytes = stdout_handle.join().unwrap_or_default();
    let stderr_bytes = stderr_handle.join().unwrap_or_default();
    let timed_out = status.is_none() && !too_much.load(Ordering::Relaxed);
    let too_much_output = too_much.load(Ordering::Relaxed);
    let (status_ok, status_code) = match status {
        Some(status) => (
            status.success(),
            status
                .code()
                .map(|code| code.to_string())
                .unwrap_or_else(|| "signal".to_string()),
        ),
        None => (false, "none".to_string()),
    };

    Ok(CommandOutput {
        status_ok,
        status_code,
        timed_out,
        too_much_output,
        stdout: stdout_bytes,
        stderr: stderr_bytes,
    })
}

fn spawn_reader<R>(mut reader: R, too_much: Arc<AtomicBool>) -> thread::JoinHandle<Vec<u8>>
where
    R: Read + Send + 'static,
{
    thread::spawn(move || {
        let mut kept = Vec::new();
        let mut total = 0u64;
        let mut buf = [0u8; 8192];
        loop {
            if too_much.load(Ordering::Relaxed) {
                break;
            }
            match reader.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    total = total.saturating_add(n as u64);
                    if total > MAX_TOOL_OUTPUT_BYTES {
                        too_much.store(true, Ordering::Relaxed);
                        break;
                    }
                    push_tail(&mut kept, &buf[..n], LOG_TAIL_BYTES);
                }
                Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => break,
            }
        }
        kept
    })
}

fn push_tail(kept: &mut Vec<u8>, data: &[u8], max: usize) {
    if data.len() >= max {
        kept.clear();
        kept.extend_from_slice(&data[data.len() - max..]);
        return;
    }
    if kept.len() + data.len() > max {
        let drop_count = kept.len() + data.len() - max;
        kept.drain(..drop_count);
    }
    kept.extend_from_slice(data);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn true_succeeds_and_false_fails() {
        let cwd = std::env::temp_dir();
        let ok = run_command("/bin/true", &[], &cwd, Duration::from_secs(5)).unwrap();
        assert!(ok.status_ok);
        let bad = run_command("/bin/false", &[], &cwd, Duration::from_secs(5)).unwrap();
        assert!(!bad.status_ok);
        let err = SystemToolchain::with_timeout(Duration::from_secs(5))
            .run("/bin/false", &[], &cwd)
            .unwrap_err();
        assert!(err.to_string().contains("false"), "{err}");
    }

    #[test]
    fn timeout_kills_a_sleeping_process() {
        let cwd = std::env::temp_dir();
        let output = run_command(
            "/bin/sleep",
            &["5".to_string()],
            &cwd,
            Duration::from_millis(300),
        )
        .unwrap();
        assert!(output.timed_out, "sleep should hit the timeout");
        assert!(!output.status_ok);
    }

    #[test]
    fn missing_program_is_reported() {
        let cwd = std::env::temp_dir();
        let err = SystemToolchain::new()
            .run("arxiv-converter-missing-tool-7f3a", &[], &cwd)
            .unwrap_err();
        assert!(matches!(err, Error::ToolMissing { .. }), "{err}");
    }
}
