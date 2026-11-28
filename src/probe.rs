//! The single injection point for operating-system access used by scans.

use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::time::{Instant, SystemTime};

use crate::exec::{self, Cmd, ExecError, Output};
use crate::sys::{self, ProcError};

/// Process facts. `start` is `None` when the process could not be queried.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProcFacts {
    pub start: Result<SystemTime, ProcError>,
    pub name: Option<String>,
    pub cwd: Result<std::path::PathBuf, ProcError>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SocketError {
    /// Socket file absent or nothing listening: the engine is stopped.
    Stopped,
    Denied,
    Timeout,
    TooLarge,
    Other,
}

/// A raw HTTP response from a Unix socket and the PID of the process that
/// served it (`None` when the kernel could not report it).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnixReply {
    pub raw: Vec<u8>,
    pub peer: Option<u32>,
}

pub trait Probe: Send + Sync {
    fn run(&self, cmd: &Cmd, deadline: Instant) -> Result<Output, ExecError>;
    fn process(&self, pid: u32) -> ProcFacts;
    /// Send `GET <path> HTTP/1.0` to a Unix socket and return the raw
    /// response (headers and body), capped at `cap` bytes, with the peer PID.
    fn unix_get(
        &self,
        socket: &Path,
        path: &str,
        deadline: Instant,
        cap: usize,
    ) -> Result<UnixReply, SocketError>;
    /// Connect to a Unix socket without sending anything and return the PID
    /// of the process serving it.
    fn unix_peer(&self, socket: &Path, deadline: Instant) -> Result<Option<u32>, SocketError>;
}

fn socket_error(e: std::io::Error) -> SocketError {
    use std::io::ErrorKind as K;
    match e.kind() {
        K::NotFound | K::ConnectionRefused => SocketError::Stopped,
        K::PermissionDenied => SocketError::Denied,
        K::TimedOut | K::WouldBlock => SocketError::Timeout,
        _ => SocketError::Other,
    }
}

/// Real system access.
pub struct SystemProbe;

impl Probe for SystemProbe {
    fn run(&self, cmd: &Cmd, deadline: Instant) -> Result<Output, ExecError> {
        exec::run(cmd, deadline)
    }

    fn process(&self, pid: u32) -> ProcFacts {
        let start = sys::process_start(pid);
        let name = sys::process_name(pid).ok().filter(|n| !n.is_empty());
        let cwd = sys::process_cwd(pid);
        ProcFacts { start, name, cwd }
    }

    fn unix_get(
        &self,
        socket: &Path,
        path: &str,
        deadline: Instant,
        cap: usize,
    ) -> Result<UnixReply, SocketError> {
        let map = socket_error;
        let mut stream = UnixStream::connect(socket).map_err(map)?;
        let peer = sys::socket_peer_pid(&stream).ok();
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(SocketError::Timeout);
        }
        stream.set_read_timeout(Some(remaining)).map_err(map)?;
        stream.set_write_timeout(Some(remaining)).map_err(map)?;
        // Constant request; `path` is built only from fixed strings. The
        // response is read to EOF, so ask for the connection to be closed
        // explicitly: OrbStack keeps HTTP/1.0 connections open otherwise.
        write!(
            stream,
            "GET {path} HTTP/1.0\r\nHost: docker\r\nConnection: close\r\n\r\n"
        )
        .map_err(map)?;
        let mut buf = Vec::new();
        stream
            .take(cap as u64 + 1)
            .read_to_end(&mut buf)
            .map_err(map)?;
        if buf.len() > cap {
            return Err(SocketError::TooLarge);
        }
        Ok(UnixReply { raw: buf, peer })
    }

    fn unix_peer(&self, socket: &Path, deadline: Instant) -> Result<Option<u32>, SocketError> {
        if Instant::now() >= deadline {
            return Err(SocketError::Timeout);
        }
        let stream = UnixStream::connect(socket).map_err(socket_error)?;
        Ok(sys::socket_peer_pid(&stream).ok())
    }
}
