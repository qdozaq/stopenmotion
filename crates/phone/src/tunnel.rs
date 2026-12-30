//! cloudflared as a child process: gives the page an address that every browser trusts.
//! Only the page and the start of a connection go through it, never a picture.

use std::io::{self, Read};
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};

/// Ends cloudflared when it is dropped, and also when this process ends in whatever way.
pub struct Tunnel {
    /// Never written to. The shell notices when it closes.
    _lifeline: Option<ChildStdin>,
    #[cfg(not(unix))]
    child: std::sync::Arc<std::sync::Mutex<Child>>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum TunnelNews {
    /// Such as `https://some-words.trycloudflare.com`.
    Ready(String),
    /// cloudflared has ended, or could not even start.
    Gone,
}

/// A shell between us and cloudflared, because even if this process is killed the system closes
/// its end of the pipe. The shell then ends cloudflared, by force if it takes too long.
///
/// Its own output must not be the one of cloudflared, whose end shows that cloudflared has ended.
/// `%1` instead of the process number, which may belong to another program later. The shell of many Linux systems,
/// dash, cannot end `%1` in a script, but keeps the number taken until it has noticed the end itself.
#[cfg(unix)]
const WATCHDOG: &str = r#"
"$@" </dev/null 2>&1 &
exec >/dev/null 2>&1
read -r nothing
it=%1
[ "${BASH_VERSION:-}" ] || it=$!
kill "$it"
for i in 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20; do
    kill -0 "$it" || exit 0
    sleep 0.1
done
kill -9 "$it"
"#;

impl Tunnel {
    /// `news` is called on another thread, `Gone` always last.
    pub fn start(
        program: &Path,
        port: u16,
        mut news: impl FnMut(TunnelNews) + Send + 'static,
    ) -> io::Result<Tunnel> {
        #[cfg(unix)]
        let mut command = {
            use std::os::unix::process::CommandExt;
            let mut command = Command::new("/bin/sh");
            command.args(["-c", WATCHDOG, "sh"]).arg(program);
            // Ctrl+C in a terminal is for us; we end it then.
            command.process_group(0);
            command.stdin(Stdio::piped()).stderr(Stdio::null());
            command
        };
        #[cfg(not(unix))]
        let mut command = {
            let mut command = Command::new(program);
            command.stdin(Stdio::null()).stderr(Stdio::piped());
            #[cfg(windows)]
            {
                // Without a console window.
                const CREATE_NO_WINDOW: u32 = 0x0800_0000;
                std::os::windows::process::CommandExt::creation_flags(&mut command, CREATE_NO_WINDOW);
            }
            command
        };
        command
            .args(["tunnel", "--config", if cfg!(windows) { "NUL" } else { "/dev/null" }, "--no-autoupdate"])
            .args(["--url", &format!("http://127.0.0.1:{port}")])
            .args(["--metrics", "127.0.0.1:0", "--grace-period", "1s"])
            .args(["--loglevel", "info", "--output", "default"])
            .stdout(Stdio::piped());
        // The user may have a tunnel of their own, whose settings must not apply here.
        for (key, _) in std::env::vars_os() {
            if key.to_string_lossy().starts_with("TUNNEL_") {
                command.env_remove(key);
            }
        }
        let mut child = command.spawn()?;
        let lifeline = child.stdin.take();
        let output = output_of(&mut child);
        #[cfg(not(unix))]
        let child = std::sync::Arc::new(std::sync::Mutex::new(child));
        let tunnel = Tunnel {
            _lifeline: lifeline,
            #[cfg(not(unix))]
            child: child.clone(),
        };
        std::thread::Builder::new()
            .name("phone tunnel".into())
            .spawn(move || {
                if let Some(output) = output {
                    listen(output, &mut news);
                }
                news(TunnelNews::Gone);
                // So that no dead process is left in the system's list.
                #[cfg(unix)]
                {
                    let mut child = child;
                    let _ = child.wait();
                }
                #[cfg(not(unix))]
                let _ = child.lock().unwrap_or_else(|e| e.into_inner()).wait();
            })?;
        Ok(tunnel)
    }
}

#[cfg(unix)]
fn output_of(child: &mut Child) -> Option<impl Read + Send + 'static> {
    child.stdout.take()
}

#[cfg(not(unix))]
fn output_of(child: &mut Child) -> Option<impl Read + Send + 'static> {
    child.stderr.take()
}

#[cfg(not(unix))]
impl Drop for Tunnel {
    fn drop(&mut self) {
        let _ = self.child.lock().unwrap_or_else(|e| e.into_inner()).kill();
    }
}

/// Reads what cloudflared says until it ends.
fn listen(mut output: impl Read, news: &mut impl FnMut(TunnelNews)) {
    let mut log = String::new();
    let mut ready = false;
    let mut buffer = [0; 4096];
    loop {
        let count = match output.read(&mut buffer) {
            Ok(0) => return,
            Ok(count) => count,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => return,
        };
        if ready {
            continue;
        }
        log += &String::from_utf8_lossy(&buffer[..count]);
        // The address alone is not enough: it leads nowhere before there is a connection.
        if let Some(address) = find_address(&log)
            && log.contains("Registered tunnel connection")
        {
            ready = true;
            news(TunnelNews::Ready(address));
            log = String::new();
        } else if log.len() > 64 << 10 {
            log = log.chars().skip(log.chars().count() / 2).collect();
        }
    }
}

fn find_address(log: &str) -> Option<String> {
    const END: &str = ".trycloudflare.com";
    log.match_indices("https://").find_map(|(at, start)| {
        let host = &log[at + start.len()..];
        let (name, after) = host.split_once(END)?;
        let fine = !name.is_empty()
            && name.len() < 64
            // Where cloudflared asks for a tunnel. It is in some error messages.
            && name != "api"
            && name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
            // Otherwise the rest of the address may still be on its way.
            && after.starts_with(|c: char| c == '/' || c.is_whitespace());
        fine.then(|| format!("{start}{name}{END}"))
    })
}

#[cfg(all(test, unix))]
#[path = "tunnel_tests.rs"]
mod tests;
