//! Operating-system process introspection. The only module allowed to use
//! `unsafe` (architecture D3).

#[cfg(target_os = "macos")]
mod macos;
#[cfg(not(target_os = "macos"))]
use std::{os::unix::net::UnixStream, path::PathBuf, time::SystemTime};

/// Failure of a process query, mapped from `errno`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProcError {
    /// `ESRCH`: no such process.
    NoSuchProcess,
    /// `EPERM`: owned by another user.
    Denied,
    Other,
    Unsupported,
}

#[cfg(target_os = "macos")]
pub use macos::{process_cwd, process_name, process_start, socket_peer_pid};

#[cfg(not(target_os = "macos"))]
pub fn process_start(_pid: u32) -> Result<SystemTime, ProcError> {
    Err(ProcError::Unsupported)
}
#[cfg(not(target_os = "macos"))]
pub fn process_name(_pid: u32) -> Result<String, ProcError> {
    Err(ProcError::Unsupported)
}
#[cfg(not(target_os = "macos"))]
pub fn process_cwd(_pid: u32) -> Result<PathBuf, ProcError> {
    Err(ProcError::Unsupported)
}

#[cfg(not(target_os = "macos"))]
pub fn socket_peer_pid(_stream: &UnixStream) -> Result<u32, ProcError> {
    Err(ProcError::Unsupported)
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;
    use std::time::SystemTime;

    #[test]
    fn own_process() {
        let pid = std::process::id();
        let cwd = process_cwd(pid).unwrap();
        assert_eq!(
            cwd,
            std::fs::canonicalize(std::env::current_dir().unwrap()).unwrap()
        );
        assert!(!process_name(pid).unwrap().is_empty());
        assert!(process_start(pid).unwrap() <= SystemTime::now());
    }

    #[test]
    fn socket_peer_is_the_serving_process() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s.sock");
        let listener = std::os::unix::net::UnixListener::bind(&path).unwrap();
        let client = std::os::unix::net::UnixStream::connect(&path).unwrap();
        let _accepted = listener.accept().unwrap();
        assert_eq!(socket_peer_pid(&client), Ok(std::process::id()));
    }

    #[test]
    fn launchd_is_denied() {
        assert_eq!(process_cwd(1), Err(ProcError::Denied));
    }

    #[test]
    fn dead_process() {
        let mut child = std::process::Command::new("/usr/bin/true").spawn().unwrap();
        let pid = child.id();
        child.wait().unwrap();
        assert_eq!(process_start(pid), Err(ProcError::NoSuchProcess));
        assert_eq!(process_cwd(pid), Err(ProcError::NoSuchProcess));
    }
}
