//! Lexical path helpers. Canonicalisation of existing paths uses
//! `std::fs::canonicalize`; these helpers cover paths that may not exist.

use std::path::{Component, Path, PathBuf};

/// Remove `.` and resolve `..` lexically, without touching the filesystem.
pub fn lexical_normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in path.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                let at_root = out.has_root() && out.parent().is_none();
                if !at_root && !out.pop() {
                    out.push("..");
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// Canonicalise a path that may not exist: existing paths are canonicalised
/// fully; missing paths through their deepest existing ancestor with the
/// remainder appended lexically. Observed paths go through
/// [`crate::model::PathObs::classify`], which also distinguishes live,
/// deleted and inaccessible paths.
pub fn canonicalize_declared(path: &Path) -> PathBuf {
    let path = lexical_normalize(path);
    if let Ok(p) = std::fs::canonicalize(&path) {
        return p;
    }
    let mut existing = path.as_path();
    let mut rest = Vec::new();
    while let Some(parent) = existing.parent() {
        if let Some(name) = existing.file_name() {
            rest.push(name.to_owned());
        }
        existing = parent;
        if let Ok(base) = std::fs::canonicalize(existing) {
            let mut out = base;
            for name in rest.iter().rev() {
                out.push(name);
            }
            return out;
        }
    }
    path
}

/// Display ID for a worktree path relative to the primary worktree's parent.
pub fn display_id(path: &Path, primary: Option<&Path>) -> String {
    if let Some(base) = primary.and_then(Path::parent)
        && let Ok(rel) = path.strip_prefix(base)
        && !rel.as_os_str().is_empty()
    {
        return rel.to_string_lossy().into_owned();
    }
    path.to_string_lossy().into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lexical() {
        assert_eq!(
            lexical_normalize(Path::new("/a/./b/../c")),
            PathBuf::from("/a/c")
        );
        assert_eq!(
            lexical_normalize(Path::new("/a/b/../../..")),
            PathBuf::from("/")
        );
    }

    #[test]
    fn declared_missing_resolves_through_ancestor() {
        let dir = tempfile::tempdir().unwrap();
        let canon = std::fs::canonicalize(dir.path()).unwrap();
        let p = canonicalize_declared(&dir.path().join("gone/deeper"));
        assert_eq!(p, canon.join("gone/deeper"));
    }

    #[test]
    fn deleted_observed_path_resolves_through_symlinked_ancestor() {
        let dir = tempfile::tempdir().unwrap();
        let canon = std::fs::canonicalize(dir.path()).unwrap();
        std::fs::create_dir(canon.join("real")).unwrap();
        std::os::unix::fs::symlink(canon.join("real"), canon.join("link")).unwrap();
        assert_eq!(
            crate::model::PathObs::classify(&canon.join("link/gone")),
            crate::model::PathObs::Deleted(canon.join("real/gone"))
        );
    }

    #[test]
    fn ids() {
        let primary = Path::new("/w/app");
        assert_eq!(display_id(Path::new("/w/app"), Some(primary)), "app");
        assert_eq!(
            display_id(Path::new("/w/app.auth"), Some(primary)),
            "app.auth"
        );
        assert_eq!(
            display_id(Path::new("/w/app/.x/y"), Some(primary)),
            "app/.x/y"
        );
        assert_eq!(display_id(Path::new("/other/z"), Some(primary)), "/other/z");
    }
}
