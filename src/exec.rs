//! Executable resolution and a deadline-aware, output-capped subprocess
//! runner. Never uses a shell; children get an allowlisted environment.

use std::ffi::{OsStr, OsString};
use std::io::Read;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use crate::model::ErrKind;

pub const NETSTAT: &str = "/usr/sbin/netstat";
pub const LSOF: &str = "/usr/sbin/lsof";
pub const NETTOP: &str = "/usr/bin/nettop";

const STDOUT_CAP: u64 = 4 << 20;
const STDERR_CAP: u64 = 64 << 10;

#[derive(Clone, Debug)]
pub struct Cmd {
    pub program: PathBuf,
    pub args: Vec<OsString>,
    /// Extra environment on top of the base allowlist.
    pub env: Vec<(&'static str, OsString)>,
    pub capture_stderr: bool,
}

impl Cmd {
    pub fn new(program: impl Into<PathBuf>) -> Self {
        Self {
            program: program.into(),
            args: Vec::new(),
            env: Vec::new(),
            capture_stderr: false,
        }
    }
    pub fn arg(mut self, a: impl AsRef<OsStr>) -> Self {
        self.args.push(a.as_ref().to_owned());
        self
    }
    pub fn args<I: IntoIterator<Item = S>, S: AsRef<OsStr>>(mut self, a: I) -> Self {
        self.args
            .extend(a.into_iter().map(|s| s.as_ref().to_owned()));
        self
    }
    /// Pass through these variables from the invoking environment, if set.
    pub fn inherit(mut self, keys: &[&'static str]) -> Self {
        for k in keys {
            if let Some(v) = std::env::var_os(k) {
                self.env.push((k, v));
            }
        }
        self
    }
    pub fn stderr(mut self) -> Self {
        self.capture_stderr = true;
        self
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Output {
    /// `None` when terminated by a signal.
    pub status: Option<i32>,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ExecError {
    #[error("executable not found")]
    NotFound,
    #[error("permission denied")]
    PermissionDenied,
    #[error("timed out")]
    Timeout,
    #[error("output exceeded the size limit")]
    OutputTooLarge,
    #[error("failed to start: {0:?}")]
    Spawn(ErrKind),
}

impl ExecError {
    pub fn kind(&self) -> ErrKind {
        match self {
            Self::NotFound => ErrKind::NotFound,
            Self::PermissionDenied => ErrKind::PermissionDenied,
            Self::Timeout => ErrKind::Timeout,
            Self::OutputTooLarge => ErrKind::TooLarge,
            Self::Spawn(k) => *k,
        }
    }
}

/// Run `cmd` until `deadline`. On timeout the direct child is killed and
/// reaped; reader threads are detached so a grandchild holding a pipe cannot
/// stall the caller.
pub fn run(cmd: &Cmd, deadline: Instant) -> Result<Output, ExecError> {
    let mut command = Command::new(&cmd.program);
    command
        .args(&cmd.args)
        .env_clear()
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(if cmd.capture_stderr {
            Stdio::piped()
        } else {
            Stdio::null()
        });
    for key in ["PATH", "HOME", "XDG_CONFIG_HOME"] {
        if let Some(v) = std::env::var_os(key) {
            command.env(key, v);
        }
    }
    for (k, v) in &cmd.env {
        command.env(k, v);
    }
    let mut child = command.spawn().map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => ExecError::NotFound,
        std::io::ErrorKind::PermissionDenied => ExecError::PermissionDenied,
        _ => ExecError::Spawn(ErrKind::from_io(&e)),
    })?;

    let (tx, rx) = mpsc::channel::<(usize, Vec<u8>, bool)>();
    let mut pipes = 0;
    if let Some(out) = child.stdout.take() {
        pipes += 1;
        spawn_reader(0, out, STDOUT_CAP, tx.clone());
    }
    if let Some(err) = child.stderr.take() {
        pipes += 1;
        spawn_reader(1, err, STDERR_CAP, tx.clone());
    }
    drop(tx);

    let mut bufs = [Vec::new(), Vec::new()];
    let mut overflow = false;
    for _ in 0..pipes {
        let remaining = deadline.saturating_duration_since(Instant::now());
        match rx.recv_timeout(remaining) {
            Ok((i, buf, over)) => {
                bufs[i] = buf;
                overflow |= over;
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(ExecError::Timeout);
            }
        }
    }
    if overflow {
        let _ = child.kill();
        let _ = child.wait();
        return Err(ExecError::OutputTooLarge);
    }
    // The child may close its pipes and keep running; never wait past the deadline.
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(2)),
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(ExecError::Timeout);
            }
            Err(e) => return Err(ExecError::Spawn(ErrKind::from_io(&e))),
        }
    };
    let [stdout, stderr] = bufs;
    Ok(Output {
        status: status.code(),
        stdout,
        stderr,
    })
}

fn spawn_reader<R: Read + Send + 'static>(
    index: usize,
    reader: R,
    cap: u64,
    tx: mpsc::Sender<(usize, Vec<u8>, bool)>,
) {
    thread::spawn(move || {
        let mut buf = Vec::new();
        let mut limited = reader.take(cap + 1);
        let _ = limited.read_to_end(&mut buf);
        let over = buf.len() as u64 > cap;
        buf.truncate(cap as usize);
        let _ = tx.send((index, buf, over));
    });
}

/// Resolve `name` from `path_var`, skipping relative entries, entries that
/// are not directories, and any entry (or resolved executable) inside one of
/// `forbidden` (repository and configuration directories).
pub fn resolve(name: &str, path_var: Option<&OsStr>, forbidden: &[PathBuf]) -> Option<PathBuf> {
    let path_var = path_var?;
    for entry in std::env::split_paths(path_var) {
        if !entry.is_absolute() {
            continue;
        }
        let Ok(dir) = std::fs::canonicalize(&entry) else {
            continue;
        };
        if !dir.is_dir() || is_inside(&dir, forbidden) {
            continue;
        }
        let candidate = dir.join(name);
        let Ok(real) = std::fs::canonicalize(&candidate) else {
            continue;
        };
        if is_inside(&real, forbidden) {
            continue;
        }
        let Ok(meta) = std::fs::metadata(&real) else {
            continue;
        };
        if meta.is_file() && meta.permissions().mode() & 0o111 != 0 {
            return Some(candidate);
        }
    }
    None
}

fn is_inside(path: &Path, roots: &[PathBuf]) -> bool {
    roots.iter().any(|r| path.starts_with(r))
}

/// The enclosing worktree root of `start`, found by walking up to a
/// directory containing `.git`, without running Git.
pub fn enclosing_worktree(start: &Path) -> Option<PathBuf> {
    let start = std::fs::canonicalize(start).ok()?;
    start
        .ancestors()
        .find(|a| a.join(".git").exists())
        .map(Path::to_path_buf)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn soon(ms: u64) -> Instant {
        Instant::now() + Duration::from_millis(ms)
    }

    #[test]
    fn runs_and_captures() {
        let out = run(&Cmd::new("/bin/echo").arg("hi"), soon(2000)).unwrap();
        assert_eq!(out.status, Some(0));
        assert_eq!(out.stdout, b"hi\n");
    }

    #[test]
    fn nonzero_exit_is_reported() {
        let out = run(
            &Cmd::new("/bin/sh")
                .args(["-c", "echo e >&2; exit 3"])
                .stderr(),
            soon(2000),
        )
        .unwrap();
        assert_eq!(out.status, Some(3));
        assert_eq!(out.stderr, b"e\n");
    }

    #[test]
    fn timeout_kills_child() {
        let start = Instant::now();
        let r = run(&Cmd::new("/bin/sleep").arg("10"), soon(200));
        assert_eq!(r, Err(ExecError::Timeout));
        assert!(start.elapsed() < Duration::from_secs(1));
    }

    #[test]
    fn grandchild_holding_pipe_does_not_stall() {
        let start = Instant::now();
        let r = run(
            &Cmd::new("/bin/sh").args(["-c", "sleep 3 & exit 0"]),
            soon(300),
        );
        assert_eq!(r, Err(ExecError::Timeout));
        assert!(start.elapsed() < Duration::from_secs(1));
    }

    #[test]
    fn output_cap_is_an_error() {
        let r = run(&Cmd::new("/usr/bin/yes"), soon(5000));
        assert_eq!(r, Err(ExecError::OutputTooLarge));
    }

    #[test]
    fn child_that_closes_its_pipes_still_times_out() {
        let started = Instant::now();
        let r = run(
            &Cmd::new("/bin/sh").args(["-c", "exec >&- 2>&-; exec /bin/sleep 10"]),
            soon(300),
        );
        assert_eq!(r, Err(ExecError::Timeout));
        assert!(started.elapsed() < std::time::Duration::from_secs(3));
    }

    #[test]
    fn missing_program() {
        assert_eq!(
            run(&Cmd::new("/nonexistent/x"), soon(1000)),
            Err(ExecError::NotFound)
        );
    }

    #[test]
    fn environment_is_allowlisted() {
        let out = run(&Cmd::new("/usr/bin/env"), soon(2000)).unwrap();
        let text = String::from_utf8(out.stdout).unwrap();
        for line in text.lines() {
            let key = line.split('=').next().unwrap();
            assert!(
                ["PATH", "HOME", "XDG_CONFIG_HOME", "LC_ALL"].contains(&key),
                "unexpected variable {key}"
            );
        }
    }

    #[test]
    fn resolution_skips_relative_and_forbidden_entries() {
        let repo = tempfile::tempdir().unwrap();
        let safe = tempfile::tempdir().unwrap();
        let repo_bin = repo.path().join("bin");
        std::fs::create_dir(&repo_bin).unwrap();
        for dir in [&repo_bin, &safe.path().to_path_buf()] {
            let tool = dir.join("faketool");
            std::fs::write(&tool, "#!/bin/sh\n").unwrap();
            std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let forbidden = vec![std::fs::canonicalize(repo.path()).unwrap()];
        let path = std::env::join_paths([
            PathBuf::from("bin"),
            repo_bin.clone(),
            safe.path().to_path_buf(),
        ])
        .unwrap();
        let found = resolve("faketool", Some(&path), &forbidden).unwrap();
        assert!(found.starts_with(std::fs::canonicalize(safe.path()).unwrap()));

        let only_repo = std::env::join_paths([repo_bin]).unwrap();
        assert_eq!(resolve("faketool", Some(&only_repo), &forbidden), None);
    }

    #[test]
    fn symlink_into_forbidden_root_is_rejected() {
        let repo = tempfile::tempdir().unwrap();
        let safe = tempfile::tempdir().unwrap();
        let real = repo.path().join("tool");
        std::fs::write(&real, "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&real, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::os::unix::fs::symlink(&real, safe.path().join("tool")).unwrap();
        let forbidden = vec![std::fs::canonicalize(repo.path()).unwrap()];
        let path = std::env::join_paths([safe.path()]).unwrap();
        assert_eq!(resolve("tool", Some(&path), &forbidden), None);
    }
}
