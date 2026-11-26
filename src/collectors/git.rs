//! `git worktree list --porcelain -z` parser.

use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::PathBuf;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GitRecord {
    pub path: PathBuf,
    pub head: Option<String>,
    pub branch: Option<String>,
    pub detached: bool,
    pub bare: bool,
    pub locked: Option<String>,
    pub prunable: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ParseError {
    #[error("record {0} does not start with a worktree path")]
    MissingPath(usize),
    #[error("record {0} has a non-UTF-8 attribute")]
    NonUtf8(usize),
}

/// Parse NUL-terminated attributes; records end with an empty attribute.
pub fn parse(bytes: &[u8]) -> Result<Vec<GitRecord>, ParseError> {
    let mut records = Vec::new();
    let mut current: Option<GitRecord> = None;
    for field in bytes.split(|b| *b == 0) {
        if field.is_empty() {
            if let Some(rec) = current.take() {
                records.push(rec);
            }
            continue;
        }
        if let Some(path) = field.strip_prefix(b"worktree ") {
            if let Some(rec) = current.take() {
                records.push(rec);
            }
            current = Some(GitRecord {
                path: PathBuf::from(OsStr::from_bytes(path)),
                ..GitRecord::default()
            });
            continue;
        }
        let index = records.len();
        let rec = current.as_mut().ok_or(ParseError::MissingPath(index))?;
        let text = std::str::from_utf8(field).map_err(|_| ParseError::NonUtf8(index))?;
        let (key, value) = match text.split_once(' ') {
            Some((k, v)) => (k, Some(v)),
            None => (text, None),
        };
        match key {
            "HEAD" => rec.head = value.map(str::to_owned),
            "branch" => {
                rec.branch = value.map(|v| v.strip_prefix("refs/heads/").unwrap_or(v).to_owned())
            }
            "detached" => rec.detached = true,
            "bare" => rec.bare = true,
            "locked" => rec.locked = Some(value.unwrap_or("").to_owned()),
            "prunable" => rec.prunable = Some(value.unwrap_or("").to_owned()),
            _ => {} // unknown attributes from newer Git are ignored
        }
    }
    if let Some(rec) = current.take() {
        records.push(rec);
    }
    Ok(records)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn z(parts: &[&str]) -> Vec<u8> {
        let mut out = Vec::new();
        for p in parts {
            out.extend_from_slice(p.as_bytes());
            out.push(0);
        }
        out
    }

    #[test]
    fn parses_all_shapes() {
        let input = z(&[
            "worktree /r/main",
            "HEAD abc",
            "branch refs/heads/main",
            "",
            "worktree /r/wt\nnl",
            "HEAD abc",
            "branch refs/heads/feature/auth",
            "",
            "worktree /r/det",
            "HEAD abc",
            "detached",
            "",
            "worktree /r/gone",
            "HEAD abc",
            "branch refs/heads/gone",
            "prunable gitdir file points to non-existent location",
            "",
            "worktree /r/locked",
            "HEAD abc",
            "branch refs/heads/l",
            "locked on usb",
            "",
            "worktree /r/lm",
            "HEAD abc",
            "branch refs/heads/lm",
            "locked",
            "future-attr x",
            "",
        ]);
        let r = parse(&input).unwrap();
        assert_eq!(r.len(), 6);
        assert_eq!(r[0].branch.as_deref(), Some("main"));
        assert_eq!(r[1].path, PathBuf::from("/r/wt\nnl"));
        assert_eq!(r[1].branch.as_deref(), Some("feature/auth"));
        assert!(r[2].detached && r[2].branch.is_none());
        assert!(r[3].prunable.as_deref().unwrap().contains("non-existent"));
        assert_eq!(r[4].locked.as_deref(), Some("on usb"));
        assert_eq!(r[5].locked.as_deref(), Some(""));
    }

    #[test]
    fn bare_and_missing_final_nul() {
        let mut input = z(&[
            "worktree /r/bare.git",
            "bare",
            "",
            "worktree /r/x",
            "HEAD abc",
        ]);
        input.pop();
        let r = parse(&input).unwrap();
        assert!(r[0].bare);
        assert_eq!(r[1].head.as_deref(), Some("abc"));
    }

    #[test]
    fn malformed_and_empty() {
        assert_eq!(parse(&z(&["HEAD abc"])), Err(ParseError::MissingPath(0)));
        assert_eq!(parse(b"").unwrap(), vec![]);
    }
}
