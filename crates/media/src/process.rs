//! Running a child process: output drained, cancellable at any moment, always reaped.

use std::io::{BufRead, BufReader, Read};
use std::process::{Child, ChildStdin, Command, ExitStatus, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crate::{Error, Progress, Result};

const POLL: Duration = Duration::from_millis(30);
/// How much of a child's stderr is kept, and how many of its last lines end up in an error.
const STDERR_BYTES: usize = 16 * 1024;
const STDERR_LINES: usize = 6;

/// A running child. Dropping it kills and reaps the child and everything the child started.
pub struct Job {
    name: &'static str,
    child: Child,
    exited: bool,
    stdout_lines: Receiver<Vec<u8>>,
    stderr_reader: JoinHandle<()>,
    stderr_tail: Arc<Mutex<Vec<u8>>>,
}

/// Without the console window that Windows opens for a program such as ffmpeg.
pub fn quiet(command: &mut Command) -> &mut Command {
    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        std::os::windows::process::CommandExt::creation_flags(command, CREATE_NO_WINDOW);
    }
    command
}

/// Its own group, so that helpers it starts (yt-dlp runs several) die with it.
fn apart(command: &mut Command) -> &mut Command {
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(command, 0);
    quiet(command)
}

/// Ends it and everything it started.
fn end(child: &mut Child) {
    #[cfg(unix)]
    {
        let group = rustix::process::Pid::from_child(child);
        let _ = rustix::process::kill_process_group(group, rustix::process::Signal::KILL);
    }
    #[cfg(windows)]
    {
        let mut all = Command::new("taskkill");
        all.args(["/T", "/F", "/PID", &child.id().to_string()]).stdout(Stdio::null()).stderr(Stdio::null());
        let _ = quiet(&mut all).status();
        let _ = child.kill();
    }
    let _ = child.wait();
}

impl Job {
    pub fn spawn(name: &'static str, command: &mut Command, stdin: Stdio) -> Result<Job> {
        let mut child = apart(command)
            .stdin(stdin)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|error| Error::Failed(format!("Could not start {name}: {error}")))?;

        let stdout = child.stdout.take().expect("stdout is piped");
        let (lines, stdout_lines) = channel();
        thread::spawn(move || {
            for line in BufReader::new(stdout).split(b'\n').map_while(|line| line.ok()) {
                if lines.send(line).is_err() {
                    break;
                }
            }
        });

        let mut stderr = child.stderr.take().expect("stderr is piped");
        let stderr_tail = Arc::new(Mutex::new(Vec::new()));
        let tail = stderr_tail.clone();
        let stderr_reader = thread::spawn(move || {
            let mut chunk = [0; 4096];
            while let Ok(count @ 1..) = stderr.read(&mut chunk) {
                let mut tail = tail.lock().unwrap();
                tail.extend_from_slice(&chunk[..count]);
                let excess = tail.len().saturating_sub(STDERR_BYTES);
                tail.drain(..excess);
            }
        });
        Ok(Job { name, child, exited: false, stdout_lines, stderr_reader, stderr_tail })
    }

    pub fn take_stdin(&mut self) -> ChildStdin {
        self.child.stdin.take().expect("stdin is piped and taken once")
    }

    /// Waits for success, passing on stdout line by line. `Cancelled` once `should_stop` is true,
    /// which is asked many times a second even while the child is silent.
    pub fn finish(
        mut self, should_stop: impl Fn() -> bool, mut on_line: impl FnMut(&str),
    ) -> Result<()> {
        loop {
            if should_stop() {
                return Err(Error::Cancelled);
            }
            match self.stdout_lines.recv_timeout(POLL) {
                Ok(line) => on_line(String::from_utf8_lossy(&line).trim_end_matches('\r')),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break,
            }
        }
        let status = loop {
            if let Some(status) = self.child.try_wait()? {
                self.exited = true;
                break status;
            }
            if should_stop() {
                return Err(Error::Cancelled);
            }
            thread::sleep(Duration::from_millis(5));
        };
        if status.success() { Ok(()) } else { Err(self.failure(status)) }
    }

    fn failure(&self, status: ExitStatus) -> Error {
        // The last words may still be in the pipe. A stray grandchild could hold it open forever.
        let deadline = Instant::now() + Duration::from_millis(500);
        while !self.stderr_reader.is_finished() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(5));
        }
        let tail = self.stderr_tail.lock().unwrap();
        let summary = last_lines(&String::from_utf8_lossy(&tail));
        if summary.contains("Unrecognized option 'fps_mode'") {
            return Error::Failed("The ffmpeg on this computer is too old. Install version 5.1 or newer.".into());
        }
        let reason = if summary.is_empty() { status.to_string() } else { summary };
        Error::Failed(format!("{} failed: {reason}", self.name))
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        if !self.exited {
            end(&mut self.child);
        }
    }
}

/// Runs a child without input to its end.
pub fn run(
    name: &'static str, command: &mut Command, progress: &Progress, on_line: impl FnMut(&str),
) -> Result<()> {
    Job::spawn(name, command, Stdio::null())?.finish(|| progress.is_cancelled(), on_line)
}

fn last_lines(log: &str) -> String {
    let lines: Vec<&str> =
        log.split(['\n', '\r']).map(str::trim).filter(|line| !line.is_empty()).collect();
    lines[lines.len().saturating_sub(STDERR_LINES)..].join("\n")
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    fn sh(script: &str) -> Command {
        let mut command = Command::new("/bin/sh");
        command.args(["-c", script]);
        command
    }

    #[test]
    fn large_output_on_both_pipes_does_not_deadlock() {
        let script = "i=0; while [ $i -lt 20000 ]; do echo out $i; echo err $i >&2; i=$((i+1)); done; exit 3";
        let mut count = 0;
        let error = run("sh", &mut sh(script), &Progress::default(), |_| count += 1).unwrap_err();
        assert_eq!(count, 20000);
        let message = error.to_string();
        assert!(message.starts_with("sh failed: err 19994\n"), "{message}");
        assert!(message.ends_with("err 19999"), "{message}");
    }

    #[test]
    fn cancel_kills_a_silent_child_and_its_children() {
        let dir = tempfile::tempdir().unwrap();
        let mark = dir.path().join("mark");
        let progress = Progress::default();
        let cancel = progress.clone();
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(200));
            cancel.cancel();
        });
        let started = Instant::now();
        let mut command = sh("(sleep 1; touch \"$MARK\") & wait");
        let result = run("sh", command.env("MARK", &mark), &progress, |_| {});
        assert!(matches!(result, Err(Error::Cancelled)));
        assert!(started.elapsed() < Duration::from_millis(600));
        thread::sleep(Duration::from_millis(1200));
        assert!(!mark.exists(), "the grandchild survived");
    }
}
