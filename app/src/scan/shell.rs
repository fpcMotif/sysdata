use std::ffi::OsStr;
use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, OnceLock, mpsc};
use std::time::{Duration, Instant};

#[derive(Clone, Debug)]
pub struct CommandResult {
    pub status: i32,
    pub output: String,
    pub timed_out: bool,
}

impl CommandResult {
    pub fn succeeded(&self) -> bool {
        self.status == 0 && !self.timed_out
    }
}

pub const PROBE_TIMEOUT: Duration = Duration::from_secs(20);
const TERMINATION_GRACE: Duration = Duration::from_secs(5);
const PIPE_GRACE: Duration = Duration::from_secs(2);

pub fn run<S: AsRef<OsStr>>(
    executable: &str,
    arguments: &[S],
    merge_stderr: bool,
    timeout: Option<Duration>,
) -> std::io::Result<CommandResult> {
    let (mut reader, writer) = std::io::pipe()?;
    let mut command = Command::new(executable);
    command
        .args(arguments)
        .env("PATH", search_path().join(":"))
        .env("HOMEBREW_NO_AUTO_UPDATE", "1")
        .stdin(Stdio::null())
        .stdout(writer.try_clone()?);
    if merge_stderr {
        command.stderr(writer);
    } else {
        drop(writer);
        command.stderr(Stdio::null());
    }
    let mut child = command.spawn()?;
    drop(command);

    let output = Arc::new(Mutex::new(Vec::new()));
    let (ended_tx, ended_rx) = mpsc::channel();
    let sink = output.clone();
    std::thread::spawn(move || {
        let mut chunk = [0u8; 16 * 1024];
        loop {
            match reader.read(&mut chunk) {
                Ok(0) | Err(_) => break,
                Ok(n) => sink.lock().unwrap_or_else(|e| e.into_inner()).extend_from_slice(&chunk[..n]),
            }
        }
        let _ = ended_tx.send(());
    });

    let pid = child.id() as libc::pid_t;
    let started = Instant::now();
    let mut timed_out = false;
    let mut killed_at: Option<Instant> = None;
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if let Some(limit) = timeout {
            if !timed_out && started.elapsed() >= limit {
                timed_out = true;
                killed_at = Some(Instant::now());
                unsafe { libc::kill(pid, libc::SIGTERM) };
            }
            if let Some(at) = killed_at
                && at.elapsed() >= TERMINATION_GRACE
            {
                unsafe { libc::kill(pid, libc::SIGKILL) };
                killed_at = None;
            }
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    if !timed_out {
        let _ = ended_rx.recv_timeout(PIPE_GRACE);
    }
    let bytes = output.lock().unwrap_or_else(|e| e.into_inner()).clone();
    Ok(CommandResult {
        status: status.code().unwrap_or(-1),
        output: String::from_utf8_lossy(&bytes).into_owned(),
        timed_out,
    })
}

pub fn which(name: &str) -> Option<String> {
    search_path().iter().map(|dir| format!("{dir}/{name}")).find(|candidate| is_executable(Path::new(candidate)))
}

pub fn shell_quote(path: &str) -> String {
    format!("'{}'", path.replace('\'', "'\\''"))
}

fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

pub fn search_path() -> &'static [String] {
    static PATH: OnceLock<Vec<String>> = OnceLock::new();
    PATH.get_or_init(|| {
        let home = super::disk::home().to_string_lossy().into_owned();
        let mut directories: Vec<String> = [
            "/opt/homebrew/bin",
            "/usr/local/bin",
            "/usr/bin",
            "/bin",
            "/usr/sbin",
            "/sbin",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        for relative in [
            ".cargo/bin",
            ".local/bin",
            "Library/pnpm",
            ".volta/bin",
            ".asdf/shims",
            ".local/share/mise/shims",
            "Library/Application Support/fnm/aliases/default/bin",
            ".bun/bin",
            ".deno/bin",
        ] {
            directories.push(format!("{home}/{relative}"));
        }
        if let Ok(version) = std::fs::read_to_string(format!("{home}/.nvm/alias/default")) {
            let version = version.trim();
            if !version.is_empty() {
                let prefix = if version.starts_with('v') { version.to_owned() } else { format!("v{version}") };
                directories.push(format!("{home}/.nvm/versions/node/{prefix}/bin"));
            }
        }
        if let Ok(inherited) = std::env::var("PATH") {
            directories.extend(inherited.split(':').filter(|s| !s.is_empty()).map(str::to_owned));
        }
        directories
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn captures_output_and_status() {
        let result = run("/bin/sh", &["-c", "echo out; echo err >&2; exit 3"], true, None).unwrap();
        assert_eq!(result.status, 3);
        assert!(result.output.contains("out") && result.output.contains("err"));
    }

    #[test]
    fn drops_stderr_when_not_merged() {
        let result = run("/bin/sh", &["-c", "echo out; echo err >&2"], false, None).unwrap();
        assert_eq!(result.output, "out\n");
    }

    #[test]
    fn a_hung_program_times_out() {
        let started = Instant::now();
        let result = run("/bin/sleep", &["30"], true, Some(Duration::from_millis(200))).unwrap();
        assert!(result.timed_out);
        assert!(!result.succeeded());
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn a_left_behind_child_does_not_hold_the_result() {
        let started = Instant::now();
        let result = run("/bin/sh", &["-c", "(sleep 30 &) ; echo done"], true, None).unwrap();
        assert!(result.output.contains("done"));
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn shell_quote_escapes_single_quotes() {
        assert_eq!(shell_quote("it's"), "'it'\\''s'");
    }
}
