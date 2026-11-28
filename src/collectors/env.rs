//! Literal dotenv parsing and safe env-file access.
//!
//! Only declared keys are retained. Values are never expanded, and anything
//! that would need expansion or is malformed is unverified, never guessed.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::io::Read;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

use crate::collectors::postgres;
use crate::model::{
    DbTarget, EnvFileObs, EnvFileState, FileId, Observed, Source, Unverifiable, WorktreeEnv,
};

pub const MAX_FILE: u64 = 256 << 10;
pub const COMPOSE_KEY: &str = "COMPOSE_PROJECT_NAME";

/// A parsed value for a wanted key. `Literal` may borrow from the input.
#[derive(Debug, PartialEq, Eq)]
pub enum RawValue<'a> {
    Literal(Cow<'a, str>),
    Unverified(Unverifiable),
}

#[derive(Debug, PartialEq, Eq)]
pub struct Entry<'a> {
    pub key: &'a str,
    pub line: u32,
    pub value: RawValue<'a>,
}

/// Parse `text`, returning the last assignment of each wanted key.
pub fn parse<'a>(text: &'a str, wanted: &[&str]) -> Vec<Entry<'a>> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut found: BTreeMap<&'a str, Entry<'a>> = BTreeMap::new();
    let mut poisoned = false;
    for (index, raw_line) in text.lines().enumerate() {
        let line_no = u32::try_from(index + 1).unwrap_or(u32::MAX);
        let line = raw_line.trim_end_matches('\r').trim_start();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let line = line
            .strip_prefix("export ")
            .map(str::trim_start)
            .unwrap_or(line);
        let Some((key, rest)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim_end();
        if !is_key(key) {
            continue;
        }
        let parsed = parse_value(rest.trim_start());
        let is_unterminated = matches!(
            parsed,
            RawValue::Unverified(Unverifiable::UnterminatedQuote)
        );
        if wanted.contains(&key) {
            let value = if poisoned {
                RawValue::Unverified(Unverifiable::UnterminatedQuote)
            } else {
                parsed
            };
            found.insert(
                key,
                Entry {
                    key,
                    line: line_no,
                    value,
                },
            );
        }
        // After an unterminated quote, other dotenv implementations consume
        // the following lines as a multiline value, so later assignments
        // cannot be trusted.
        poisoned |= is_unterminated;
    }
    found.into_values().collect()
}

fn is_key(k: &str) -> bool {
    let mut chars = k.chars();
    matches!(chars.next(), Some(c) if c == '_' || c.is_ascii_alphabetic())
        && chars.all(|c| c == '_' || c.is_ascii_alphanumeric())
}

fn parse_value(v: &str) -> RawValue<'_> {
    use RawValue::*;
    if let Some(inner) = v.strip_prefix('\'') {
        return match inner.split_once('\'') {
            Some((lit, after)) if is_trailer(after) => Literal(Cow::Borrowed(lit)),
            Some(_) => Unverified(Unverifiable::MalformedValue),
            None => Unverified(Unverifiable::UnterminatedQuote),
        };
    }
    if let Some(inner) = v.strip_prefix('"') {
        let mut out = String::new();
        let mut chars = inner.char_indices();
        while let Some((i, c)) = chars.next() {
            match c {
                '"' => {
                    return if is_trailer(&inner[i + 1..]) {
                        Literal(Cow::Owned(out))
                    } else {
                        Unverified(Unverifiable::MalformedValue)
                    };
                }
                '\\' => match chars.next().map(|(_, c)| c) {
                    Some('n') => out.push('\n'),
                    Some('t') => out.push('\t'),
                    Some('"') => out.push('"'),
                    Some('\\') => out.push('\\'),
                    Some('$') => out.push('$'),
                    _ => return Unverified(Unverifiable::MalformedValue),
                },
                '$' | '`' => return Unverified(Unverifiable::Interpolation),
                c => out.push(c),
            }
        }
        return Unverified(Unverifiable::UnterminatedQuote);
    }
    let end = v
        .char_indices()
        .find(|&(i, c)| c == '#' && i > 0 && v[..i].ends_with([' ', '\t']))
        .map(|(i, _)| i)
        .unwrap_or(v.len());
    let lit = v[..end].trim();
    if lit.contains(['$', '`']) {
        return Unverified(Unverifiable::Interpolation);
    }
    Literal(Cow::Borrowed(lit))
}

fn is_trailer(s: &str) -> bool {
    let s = s.trim_start();
    s.is_empty() || s.starts_with('#')
}

/// What the configuration asks to read from env files.
#[derive(Clone, Debug, Default)]
pub struct Wanted {
    /// `(port name, env key)`.
    pub ports: Vec<(String, String)>,
    pub database: Option<String>,
    /// Whether a missing `COMPOSE_PROJECT_NAME` should be reported.
    pub compose_required: bool,
}

enum KeyState<'a> {
    Unset,
    Set(RawValue<'a>, Source),
    Unverified(Unverifiable, Option<Source>),
}

/// Read `files` (relative names, in precedence order) from `root`.
pub fn collect(root: &Path, files: &[String], wanted: &Wanted) -> WorktreeEnv {
    let mut keys: Vec<&str> = wanted.ports.iter().map(|(_, k)| k.as_str()).collect();
    keys.extend(wanted.database.as_deref());
    keys.push(COMPOSE_KEY);
    keys.sort_unstable();
    keys.dedup();

    let mut env = WorktreeEnv::default();
    let mut texts: Vec<(String, String)> = Vec::new();
    let mut unreadable: Vec<(usize, Unverifiable)> = Vec::new();
    for name in files {
        let (state, text) = open(root, name);
        match &state {
            EnvFileState::Outside { .. } => {
                unreadable.push((texts.len(), Unverifiable::OutsideWorktree))
            }
            EnvFileState::Rejected { reason } => unreadable.push((texts.len(), *reason)),
            _ => {}
        }
        texts.push((name.clone(), text.unwrap_or_default()));
        env.files.push(EnvFileObs {
            file: name.clone(),
            state,
        });
    }

    let mut states: BTreeMap<&str, KeyState<'_>> =
        keys.iter().map(|k| (*k, KeyState::Unset)).collect();
    for (index, (name, text)) in texts.iter().enumerate() {
        if let Some((_, reason)) = unreadable.iter().find(|(i, _)| *i == index) {
            // An unreadable later file may override any key.
            for state in states.values_mut() {
                *state = KeyState::Unverified(*reason, None);
            }
            continue;
        }
        for entry in parse(text, &keys) {
            let source = Source {
                file: name.clone(),
                line: entry.line,
                key: entry.key.to_owned(),
            };
            let state = match entry.value {
                RawValue::Unverified(r) => KeyState::Unverified(r, Some(source)),
                v => KeyState::Set(v, source),
            };
            states.insert(entry.key, state);
        }
    }

    for (name, key) in &wanted.ports {
        let obs = convert(states.get(key.as_str()), |v| {
            let v = v.trim();
            let valid = !v.is_empty() && v.len() <= 5 && v.bytes().all(|b| b.is_ascii_digit());
            valid
                .then(|| v.parse::<u16>().ok())
                .flatten()
                .filter(|p| *p > 0)
                .ok_or(Unverifiable::InvalidPort)
        });
        env.ports.insert(name.clone(), obs);
    }
    if let Some(key) = &wanted.database {
        env.database = Some(convert::<DbTarget>(
            states.get(key.as_str()),
            postgres::parse,
        ));
    }
    let compose = convert(states.get(COMPOSE_KEY), |v| {
        crate::config::valid_project(v)
            .then(|| v.to_owned())
            .ok_or(Unverifiable::InvalidName)
    });
    if wanted.compose_required || !matches!(compose, Observed::Missing) {
        env.compose_project = Some(compose);
    }
    env
}

fn convert<T>(
    state: Option<&KeyState<'_>>,
    f: impl FnOnce(&str) -> Result<T, Unverifiable>,
) -> Observed<T> {
    match state {
        None | Some(KeyState::Unset) => Observed::Missing,
        Some(KeyState::Unverified(reason, source)) => Observed::Unverified {
            reason: *reason,
            source: source.clone(),
        },
        Some(KeyState::Set(RawValue::Literal(v), source)) => match f(v) {
            Ok(value) => Observed::Value {
                value,
                source: source.clone(),
            },
            Err(reason) => Observed::Unverified {
                reason,
                source: Some(source.clone()),
            },
        },
        Some(KeyState::Set(RawValue::Unverified(reason), source)) => Observed::Unverified {
            reason: *reason,
            source: Some(source.clone()),
        },
    }
}

/// Open one env file safely. Files resolving outside `root` are never read.
fn open(root: &Path, name: &str) -> (EnvFileState, Option<String>) {
    let path = root.join(name);
    match std::fs::symlink_metadata(&path) {
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return (EnvFileState::Absent, None);
        }
        Err(_) => {
            return (
                EnvFileState::Rejected {
                    reason: Unverifiable::Unreadable,
                },
                None,
            );
        }
    }
    let Ok(real) = std::fs::canonicalize(&path) else {
        // A dangling symlink resolves nowhere we may read.
        return (EnvFileState::Outside { id: None }, None);
    };
    let Ok(root_real) = std::fs::canonicalize(root) else {
        return (
            EnvFileState::Rejected {
                reason: Unverifiable::Unreadable,
            },
            None,
        );
    };
    if !real.starts_with(&root_real) {
        let id = std::fs::metadata(&real).ok().map(|m| FileId {
            dev: m.dev(),
            ino: m.ino(),
        });
        return (EnvFileState::Outside { id }, None);
    }
    let meta = match std::fs::metadata(&real) {
        Ok(m) => m,
        Err(_) => {
            return (
                EnvFileState::Rejected {
                    reason: Unverifiable::Unreadable,
                },
                None,
            );
        }
    };
    if !meta.is_file() {
        return (
            EnvFileState::Rejected {
                reason: Unverifiable::NotRegularFile,
            },
            None,
        );
    }
    if meta.len() > MAX_FILE {
        return (
            EnvFileState::Rejected {
                reason: Unverifiable::FileTooLarge,
            },
            None,
        );
    }
    let Ok(file) = std::fs::File::open(&real) else {
        return (
            EnvFileState::Rejected {
                reason: Unverifiable::Unreadable,
            },
            None,
        );
    };
    let id = match file.metadata() {
        Ok(m) if m.is_file() => FileId {
            dev: m.dev(),
            ino: m.ino(),
        },
        _ => {
            return (
                EnvFileState::Rejected {
                    reason: Unverifiable::NotRegularFile,
                },
                None,
            );
        }
    };
    let mut bytes = Vec::new();
    if file.take(MAX_FILE + 1).read_to_end(&mut bytes).is_err() {
        return (
            EnvFileState::Rejected {
                reason: Unverifiable::Unreadable,
            },
            None,
        );
    }
    if bytes.len() as u64 > MAX_FILE {
        return (
            EnvFileState::Rejected {
                reason: Unverifiable::FileTooLarge,
            },
            None,
        );
    }
    match String::from_utf8(bytes) {
        Ok(text) => (EnvFileState::Read { id }, Some(text)),
        Err(_) => (
            EnvFileState::Rejected {
                reason: Unverifiable::Unreadable,
            },
            None,
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn lit(s: &str) -> RawValue<'_> {
        RawValue::Literal(Cow::Borrowed(s))
    }

    fn one<'a>(text: &'a str, key: &str) -> Option<RawValue<'a>> {
        parse(text, &[key]).into_iter().next().map(|e| e.value)
    }

    #[test]
    fn accepted_syntax() {
        assert_eq!(one("PORT=3000", "PORT"), Some(lit("3000")));
        assert_eq!(one("export PORT = 3001 # web", "PORT"), Some(lit("3001")));
        assert_eq!(one("PORT='a#b' # c", "PORT"), Some(lit("a#b")));
        assert_eq!(one("PORT=a#b", "PORT"), Some(lit("a#b")));
        assert_eq!(
            one("PORT=\"x\\\"y\\n\"", "PORT"),
            Some(RawValue::Literal(Cow::Owned("x\"y\n".into())))
        );
        assert_eq!(one("\u{feff}PORT=1\r\n", "PORT"), Some(lit("1")));
        assert_eq!(one("PORT=", "PORT"), Some(lit("")));
    }

    #[test]
    fn last_assignment_wins_with_line() {
        let e = parse("PORT=1\n# c\nPORT=2\n", &["PORT"]);
        assert_eq!(e.len(), 1);
        assert_eq!(e[0].line, 3);
        assert_eq!(e[0].value, lit("2"));
    }

    #[test]
    fn unsupported_values() {
        use Unverifiable as U;
        assert_eq!(
            one("PORT=$BASE", "PORT"),
            Some(RawValue::Unverified(U::Interpolation))
        );
        assert_eq!(
            one("PORT=\"${X}\"", "PORT"),
            Some(RawValue::Unverified(U::Interpolation))
        );
        assert_eq!(
            one("PORT=`cmd`", "PORT"),
            Some(RawValue::Unverified(U::Interpolation))
        );
        assert_eq!(
            one("PORT='abc", "PORT"),
            Some(RawValue::Unverified(U::UnterminatedQuote))
        );
        assert_eq!(
            one("PORT='a' b", "PORT"),
            Some(RawValue::Unverified(U::MalformedValue))
        );
        assert_eq!(
            one("A=\"multi\nPORT=3000\n\"", "PORT"),
            Some(RawValue::Unverified(U::UnterminatedQuote)),
            "assignments after an unterminated quote are not trusted"
        );
        assert_eq!(one("PORT=1", "OTHER"), None);
    }

    fn wanted() -> Wanted {
        Wanted {
            ports: vec![("web".into(), "PORT".into())],
            database: Some("DATABASE_URL".into()),
            compose_required: true,
        }
    }

    #[test]
    fn multi_file_precedence_and_conversion() {
        let d = tempfile::tempdir().unwrap();
        fs::write(
            d.path().join(".env"),
            "PORT=3000\nDATABASE_URL=postgres://u:CANARY_1@localhost:5433/app\n",
        )
        .unwrap();
        fs::write(
            d.path().join(".env.local"),
            "PORT=3001\nCOMPOSE_PROJECT_NAME=app-x\n",
        )
        .unwrap();
        let env = collect(d.path(), &[".env".into(), ".env.local".into()], &wanted());
        let Observed::Value { value, source } = &env.ports["web"] else {
            panic!()
        };
        assert_eq!(
            (*value, source.file.as_str(), source.line),
            (3001, ".env.local", 1)
        );
        assert_eq!(
            env.database.as_ref().unwrap().value(),
            Some(&DbTarget {
                port: 5433,
                name: "app".into()
            })
        );
        assert_eq!(
            env.compose_project
                .as_ref()
                .unwrap()
                .value()
                .map(String::as_str),
            Some("app-x")
        );
        assert!(!format!("{env:?}").contains("CANARY_1"));
    }

    #[test]
    fn missing_invalid_and_absent() {
        let d = tempfile::tempdir().unwrap();
        fs::write(
            d.path().join(".env"),
            "PORT=99999\nCOMPOSE_PROJECT_NAME=Bad Name\n",
        )
        .unwrap();
        let env = collect(d.path(), &[".env".into(), ".env.local".into()], &wanted());
        assert!(matches!(
            env.ports["web"],
            Observed::Unverified {
                reason: Unverifiable::InvalidPort,
                ..
            }
        ));
        assert_eq!(env.database, Some(Observed::Missing));
        assert!(matches!(
            env.compose_project,
            Some(Observed::Unverified {
                reason: Unverifiable::InvalidName,
                ..
            })
        ));
        assert_eq!(env.files[1].state, EnvFileState::Absent);
    }

    #[test]
    fn symlink_outside_is_never_read_and_poisons_later_keys() {
        let other = tempfile::tempdir().unwrap();
        fs::write(other.path().join("shared.env"), "PORT=4000\n").unwrap();
        let d = tempfile::tempdir().unwrap();
        fs::write(d.path().join(".env"), "PORT=3000\n").unwrap();
        std::os::unix::fs::symlink(other.path().join("shared.env"), d.path().join(".env.local"))
            .unwrap();
        let env = collect(d.path(), &[".env".into(), ".env.local".into()], &wanted());
        assert!(matches!(
            env.files[1].state,
            EnvFileState::Outside { id: Some(_) }
        ));
        assert!(matches!(
            env.ports["web"],
            Observed::Unverified {
                reason: Unverifiable::OutsideWorktree,
                ..
            }
        ));
    }

    #[test]
    fn hardlinks_share_identity_and_fifo_is_rejected() {
        let a = tempfile::tempdir().unwrap();
        let b = tempfile::tempdir().unwrap();
        fs::write(a.path().join(".env"), "PORT=1\n").unwrap();
        if fs::hard_link(a.path().join(".env"), b.path().join(".env")).is_ok() {
            let ea = collect(a.path(), &[".env".into()], &wanted());
            let eb = collect(b.path(), &[".env".into()], &wanted());
            assert_eq!(ea.files[0].state, eb.files[0].state);
        }
        let c = tempfile::tempdir().unwrap();
        let fifo = c.path().join(".env");
        let status = std::process::Command::new("/usr/bin/mkfifo")
            .arg(&fifo)
            .status()
            .unwrap();
        assert!(status.success());
        let ec = collect(c.path(), &[".env".into()], &wanted());
        assert_eq!(
            ec.files[0].state,
            EnvFileState::Rejected {
                reason: Unverifiable::NotRegularFile
            }
        );
    }

    #[test]
    fn oversized_file() {
        let d = tempfile::tempdir().unwrap();
        fs::write(d.path().join(".env"), vec![b'#'; (MAX_FILE + 1) as usize]).unwrap();
        let env = collect(d.path(), &[".env".into()], &wanted());
        assert_eq!(
            env.files[0].state,
            EnvFileState::Rejected {
                reason: Unverifiable::FileTooLarge
            }
        );
    }

    #[test]
    fn unreadable_file_is_not_absent() {
        use std::os::unix::fs::PermissionsExt;
        let d = tempfile::tempdir().unwrap();
        let locked = d.path().join("locked");
        fs::create_dir(&locked).unwrap();
        fs::write(locked.join(".env"), "PORT=3000\n").unwrap();
        fs::write(d.path().join(".env"), "PORT=3000\n").unwrap();
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
        if fs::read_dir(&locked).is_ok() {
            // Running as root: permissions do not deny access.
            fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();
            return;
        }
        let env = collect(d.path(), &[".env".into(), "locked/.env".into()], &wanted());
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(
            env.files[1].state,
            EnvFileState::Rejected {
                reason: Unverifiable::Unreadable
            }
        );
    }
}
