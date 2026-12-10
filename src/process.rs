use std::io::{self, Read};
use std::path::Path;
use std::process::{Child, ChildStdout, Command, ExitStatus, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail, ensure};

const OUTPUT_LIMIT: usize = 1024 * 1024;

pub fn quiet_command(path: &Path) -> Command {
    let mut command = Command::new(path);
    command.stdin(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000); // CREATE_NO_WINDOW
    }
    command
}

pub struct ManagedChild(Child);

impl ManagedChild {
    pub fn spawn(command: &mut Command) -> io::Result<Self> {
        command.spawn().map(Self)
    }

    pub fn id(&self) -> u32 {
        self.0.id()
    }

    pub fn take_stdout(&mut self) -> Option<ChildStdout> {
        self.0.stdout.take()
    }

    pub fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
        self.0.try_wait()
    }

    pub fn stop(&mut self) -> io::Result<()> {
        if self.try_wait()?.is_none() {
            if let Err(error) = self.0.kill()
                && self.try_wait()?.is_none()
            {
                return Err(error);
            }
            self.0.wait()?;
        }
        Ok(())
    }
}

impl Drop for ManagedChild {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

pub fn run(path: &Path, args: &[&str], timeout: Duration) -> Result<String> {
    capture(path, args, timeout, false)
}

pub fn adb_snapshot(path: &Path, timeout: Duration) -> Result<String> {
    capture(path, &["track-devices", "--proto-text"], timeout, true)
}

fn capture(path: &Path, args: &[&str], timeout: Duration, framed: bool) -> Result<String> {
    let mut command = quiet_command(path);
    command
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = ManagedChild::spawn(&mut command)
        .with_context(|| format!("could not start {}", path.display()))?;
    let mut stdout = child.take_stdout().context("missing command stdout")?;
    let mut stderr = child.0.stderr.take().context("missing command stderr")?;
    let deadline = Instant::now() + timeout;
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let (mut out_closed, mut err_closed) = (false, false);

    while Instant::now() < deadline {
        let before = out.len() + err.len();
        if !out_closed {
            out_closed = drain(&mut stdout, &mut out, OUTPUT_LIMIT - before)?;
        }
        if !err_closed {
            let remaining = OUTPUT_LIMIT - out.len() - err.len();
            err_closed = drain(&mut stderr, &mut err, remaining)?;
        }
        // Windows adb writes this text stream through a CRT in text mode.
        // The length was computed by the server before LF became CRLF.
        if framed && cfg!(windows) {
            out.retain(|byte| *byte != b'\r');
        }
        if framed && out.len() >= 4 {
            let size = usize::from_str_radix(std::str::from_utf8(&out[..4])?, 16)
                .context("invalid ADB snapshot header")?;
            if out.len() >= size + 4 {
                child
                    .stop()
                    .context("could not release ADB snapshot reader")?;
                return String::from_utf8(out[4..size + 4].to_vec())
                    .context("invalid ADB snapshot");
            }
        }
        if out_closed
            && err_closed
            && let Some(status) = child.try_wait()?
        {
            let output = String::from_utf8_lossy(&out);
            let errors = String::from_utf8_lossy(&err);
            ensure!(
                status.success() && !framed,
                "{} {} exited with {status}: {} {}",
                path.display(),
                args.join(" "),
                output.trim(),
                errors.trim()
            );
            return if err.is_empty() {
                Ok(output.into_owned())
            } else {
                Ok(format!("{output}\n{errors}"))
            };
        }
        if before == out.len() + err.len() {
            thread::sleep(Duration::from_millis(10));
        }
    }
    bail!(
        "{} {} timed out after {} ms",
        path.display(),
        args.join(" "),
        timeout.as_millis()
    );
}

#[cfg(windows)]
fn drain<R: Read + std::os::windows::io::AsRawHandle>(
    pipe: &mut R,
    bytes: &mut Vec<u8>,
    remaining: usize,
) -> io::Result<bool> {
    use std::ptr::null_mut;
    use windows_sys::Win32::Foundation::{ERROR_BROKEN_PIPE, ERROR_PIPE_NOT_CONNECTED};
    use windows_sys::Win32::System::Pipes::PeekNamedPipe;

    let mut available = 0;
    // The pipe is live and this process is its only reader.
    let ok = unsafe {
        PeekNamedPipe(
            pipe.as_raw_handle(),
            null_mut(),
            0,
            null_mut(),
            &mut available,
            null_mut(),
        )
    };
    if ok == 0 {
        let error = io::Error::last_os_error();
        return match error.raw_os_error().map(|code| code as u32) {
            Some(ERROR_BROKEN_PIPE | ERROR_PIPE_NOT_CONNECTED) => Ok(true),
            _ => Err(error),
        };
    }
    if available == 0 {
        return Ok(false);
    }
    read_pipe(pipe, bytes, remaining, available as usize)
}

#[cfg(unix)]
fn drain<R: Read + std::os::fd::AsRawFd>(
    pipe: &mut R,
    bytes: &mut Vec<u8>,
    remaining: usize,
) -> io::Result<bool> {
    let mut fd = libc::pollfd {
        fd: pipe.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    // A single initialized descriptor is valid for the duration of this call.
    match unsafe { libc::poll(&mut fd, 1, 0) } {
        0 => Ok(false),
        -1 => match io::Error::last_os_error() {
            error if error.kind() == io::ErrorKind::Interrupted => Ok(false),
            error => Err(error),
        },
        _ => read_pipe(pipe, bytes, remaining, usize::MAX),
    }
}

fn read_pipe(
    pipe: &mut impl Read,
    bytes: &mut Vec<u8>,
    remaining: usize,
    available: usize,
) -> io::Result<bool> {
    let mut buffer = [0; 8192];
    let limit = buffer.len().min(remaining + 1).min(available);
    match pipe.read(&mut buffer[..limit]) {
        Ok(0) => Ok(true),
        Ok(size) if size <= remaining => {
            bytes.extend_from_slice(&buffer[..size]);
            Ok(false)
        }
        Ok(_) => Err(io::Error::other("command output exceeded 1 MiB")),
        Err(error) if error.kind() == io::ErrorKind::Interrupted => Ok(false),
        Err(error) => Err(error),
    }
}
