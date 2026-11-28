//! libproc calls for process cwd, name and start time, and the peer PID of a
//! connected Unix socket.
//!
//! Review checklist for any change (risk R7):
//! - buffers are zero-initialised and fully owned by this function;
//! - the return value of `proc_pidinfo` must equal `size_of::<T>()` before
//!   the buffer is read;
//! - strings are read with `CStr::from_bytes_until_nul` within the buffer.
#![allow(unsafe_code)]

use std::ffi::CStr;
use std::mem::{MaybeUninit, size_of};
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use super::ProcError;

fn last_error() -> ProcError {
    match std::io::Error::last_os_error().raw_os_error() {
        Some(libc::ESRCH) => ProcError::NoSuchProcess,
        Some(libc::EPERM) => ProcError::Denied,
        _ => ProcError::Other,
    }
}

/// Call `proc_pidinfo` for a fixed-size flavor `T`.
fn pidinfo<T>(pid: u32, flavor: libc::c_int) -> Result<T, ProcError> {
    let pid = libc::c_int::try_from(pid).map_err(|_| ProcError::Other)?;
    let mut buf = MaybeUninit::<T>::zeroed();
    let size = libc::c_int::try_from(size_of::<T>()).map_err(|_| ProcError::Other)?;
    // SAFETY: `buf` is a valid, writable allocation of exactly `size` bytes
    // that lives for the duration of the call.
    let n = unsafe { libc::proc_pidinfo(pid, flavor, 0, buf.as_mut_ptr().cast(), size) };
    if n <= 0 {
        return Err(last_error());
    }
    if n != size {
        return Err(ProcError::Other);
    }
    // SAFETY: the kernel filled all `size` bytes (checked above), and `T` is
    // a plain C struct for which any bit pattern (including zero) is valid.
    Ok(unsafe { buf.assume_init() })
}

/// Process start time.
pub fn process_start(pid: u32) -> Result<SystemTime, ProcError> {
    let info: libc::proc_bsdinfo = pidinfo(pid, libc::PROC_PIDTBSDINFO)?;
    let since = Duration::from_secs(info.pbi_start_tvsec)
        + Duration::from_micros(info.pbi_start_tvusec.min(999_999));
    Ok(UNIX_EPOCH + since)
}

/// Current working directory as recorded by the kernel. The path may no
/// longer exist.
pub fn process_cwd(pid: u32) -> Result<PathBuf, ProcError> {
    let info: libc::proc_vnodepathinfo = pidinfo(pid, libc::PROC_PIDVNODEPATHINFO)?;
    let raw = &info.pvi_cdir.vip_path;
    // SAFETY: `vip_path` is a `[[c_char; 32]; 32]` (MAXPATHLEN bytes) of
    // contiguous, initialised memory inside `info`; viewing it as bytes of
    // the same total size is sound.
    let bytes = unsafe { std::slice::from_raw_parts(raw.as_ptr().cast::<u8>(), size_of_val(raw)) };
    let path = CStr::from_bytes_until_nul(bytes).map_err(|_| ProcError::Other)?;
    if path.is_empty() {
        return Err(ProcError::Other);
    }
    Ok(PathBuf::from(std::ffi::OsStr::from_bytes(path.to_bytes())))
}

/// Short process name.
pub fn process_name(pid: u32) -> Result<String, ProcError> {
    let pid = libc::c_int::try_from(pid).map_err(|_| ProcError::Other)?;
    let mut buf = [0u8; 256];
    // SAFETY: `buf` is writable for `buf.len()` bytes for the duration of the
    // call; `proc_name` writes at most that many bytes.
    let n = unsafe { libc::proc_name(pid, buf.as_mut_ptr().cast(), buf.len() as u32) };
    if n <= 0 {
        return Err(last_error());
    }
    let len = (n as usize).min(buf.len());
    Ok(String::from_utf8_lossy(&buf[..len]).into_owned())
}

/// PID of the process on the other end of a connected Unix socket, as
/// recorded by the kernel (`LOCAL_PEERPID`). It cannot be spoofed by the peer.
pub fn socket_peer_pid(stream: &UnixStream) -> Result<u32, ProcError> {
    let mut pid: libc::pid_t = 0;
    let mut len =
        libc::socklen_t::try_from(size_of::<libc::pid_t>()).map_err(|_| ProcError::Other)?;
    // SAFETY: `pid` and `len` are valid, writable locals that outlive the
    // call, `len` holds the size of `pid`, and the descriptor is owned by
    // `stream`, which is borrowed for the duration of the call.
    let rc = unsafe {
        libc::getsockopt(
            stream.as_raw_fd(),
            libc::SOL_LOCAL,
            libc::LOCAL_PEERPID,
            (&raw mut pid).cast(),
            &raw mut len,
        )
    };
    if rc != 0 {
        return Err(last_error());
    }
    if usize::try_from(len).ok() != Some(size_of::<libc::pid_t>()) {
        return Err(ProcError::Other);
    }
    u32::try_from(pid)
        .ok()
        .filter(|p| *p > 0)
        .ok_or(ProcError::Other)
}
