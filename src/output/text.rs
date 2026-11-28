//! Human-readable report (PRD §3).

use std::fmt::Write;

use super::sanitize::line;
use crate::model::{
    CoverageState, EnvFileState, Evidence, Finding, PathObs, Proc, ProcStatus, Severity,
};
use crate::report::Report;
use crate::scan::FatalError;

const W: usize = 400;

pub fn report(r: &Report, color: bool) -> String {
    let mut out = String::new();
    let s = &r.summary;
    let _ = writeln!(
        out,
        "Forvi | {} worktree{} | {} error{} | {} warning{} | {} unverified | {}",
        s.worktrees,
        plural(s.worktrees),
        s.errors,
        plural(s.errors),
        s.warnings,
        plural(s.warnings),
        s.unverified,
        r.status.label()
    );
    let mut infos = Vec::new();
    for f in &r.findings {
        if f.severity == Severity::Info {
            infos.push(f);
            continue;
        }
        out.push('\n');
        finding(&mut out, f, color);
    }
    if !infos.is_empty() {
        out.push('\n');
        for f in infos {
            let _ = writeln!(
                out,
                "{} {:<24} {}",
                paint(
                    &format!("{:<7}", Severity::Info.label()),
                    Severity::Info,
                    color
                ),
                f.code,
                subject(f)
            );
        }
    }
    out.push('\n');
    let coverage: Vec<String> = r
        .coverage
        .all()
        .iter()
        .map(|(name, c)| {
            let state = match c.state {
                CoverageState::Complete => "complete",
                CoverageState::Partial => "partial",
                CoverageState::Unavailable => "unavailable",
                CoverageState::NotApplicable => "n/a",
            };
            let opt = if c.required || c.state == CoverageState::NotApplicable {
                ""
            } else {
                " (optional)"
            };
            let notes = if c.notes.is_empty() {
                String::new()
            } else {
                format!(" — {}", line(&c.notes.join("; "), 120))
            };
            format!("{name} {state}{opt}{notes}")
        })
        .collect();
    let _ = writeln!(out, "Coverage: {}", coverage.join(" · "));
    if !r.checks.any() {
        let _ = writeln!(
            out,
            "Note: no isolation checks are configured. Declare [[ports]], [database] or [compose] in .forvi.toml; until then a clean report verifies nothing."
        );
    }
    if r.status == crate::report::Status::Pass && s.unverified > 0 {
        let _ = writeln!(
            out,
            "Note: {} value(s) could not be verified in idle worktrees; their isolation is not proven.",
            s.unverified
        );
    }
    out
}

fn plural(n: usize) -> &'static str {
    if n == 1 { "" } else { "s" }
}

fn paint(text: &str, sev: Severity, color: bool) -> String {
    if !color {
        return text.to_owned();
    }
    let code = match sev {
        Severity::Error => "31;1",
        Severity::Warning => "33;1",
        Severity::Info => "36",
    };
    format!("\x1b[{code}m{text}\x1b[0m")
}

fn subject(f: &Finding) -> String {
    let who = f
        .worktree_ids
        .iter()
        .map(|w| w.0.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    let what = f
        .resource
        .as_ref()
        .map(ToString::to_string)
        .unwrap_or_default();
    line(
        &[who, what]
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join("  "),
        W,
    )
}

fn finding(out: &mut String, f: &Finding, color: bool) {
    let label = format!("{:<7}", f.severity.label());
    let _ = writeln!(
        out,
        "{} {:<24} {}",
        paint(&label, f.severity, color),
        f.code,
        subject(f)
    );
    if let Some(e) = &f.expected {
        let _ = writeln!(out, "        Expected: {}", line(&e.to_string(), W));
    }
    if let Some(o) = &f.observed {
        let _ = writeln!(out, "        Observed: {}", line(&o.to_string(), W));
    }
    for ev in &f.evidence {
        let _ = writeln!(out, "        Evidence: {}", line(&evidence(ev), W));
    }
    let _ = writeln!(out, "        Confidence: {:?}", f.confidence);
    let _ = writeln!(out, "        Action: {}", line(&f.suggestion, W));
}

pub fn proc_label(p: &Proc) -> String {
    let name = p.name.as_deref().unwrap_or("?");
    let cwd = match &p.cwd {
        Some(PathObs::Live(path)) => format!(" cwd={}", path.display()),
        Some(PathObs::Deleted(path)) => format!(" cwd={} (deleted)", path.display()),
        Some(PathObs::Inaccessible(_)) => " cwd=inaccessible".into(),
        None => String::new(),
    };
    let status = match p.status {
        ProcStatus::Alive => "",
        ProcStatus::Exited => " (exited)",
        ProcStatus::Reused => " (PID reused)",
        ProcStatus::Denied => " (another user)",
        ProcStatus::Unknown => " (unknown)",
    };
    format!("PID {} {name}{cwd}{status}", p.pid)
}

pub fn evidence(ev: &Evidence) -> String {
    match ev {
        Evidence::Pin { worktree, field } => format!("pin {field} for {worktree}"),
        Evidence::EnvValue { worktree, source } => format!("{source} ({worktree})"),
        Evidence::Listener {
            addr,
            port,
            binder,
            family,
        } => {
            let b = binder
                .as_ref()
                .map(|p| format!(", bound by {}", proc_label(p)))
                .unwrap_or_default();
            format!("listener {addr}:{port} {family:?}{b}")
        }
        Evidence::Holder { process, confirmed } => {
            format!(
                "holder {}{}",
                proc_label(process),
                if *confirmed { " (confirmed)" } else { "" }
            )
        }
        Evidence::Compose {
            container,
            project,
            working_dir,
            running,
        } => {
            let wd = match working_dir {
                Some(PathObs::Live(p)) => format!(", working dir {}", p.display()),
                Some(PathObs::Deleted(p)) => format!(", working dir {} (deleted)", p.display()),
                Some(PathObs::Inaccessible(_)) => ", working dir inaccessible".into(),
                None => String::new(),
            };
            format!(
                "container {container} (project {project}{wd}, {})",
                if *running { "running" } else { "stopped" }
            )
        }
        Evidence::Git { path, state } => format!("git worktree {} is {state}", path.display()),
        Evidence::EnvFile {
            worktree,
            file,
            state,
        } => {
            let what = match state {
                EnvFileState::Absent => "absent".to_owned(),
                EnvFileState::Read { .. } => "read".to_owned(),
                EnvFileState::Outside { .. } => "links outside the worktree (not read)".to_owned(),
                EnvFileState::Rejected { reason } => format!("not read: {}", reason.describe()),
            };
            format!("{worktree}/{file}: {what}")
        }
        Evidence::Association { reason, .. } => format!("repository evidence: {reason}"),
        Evidence::Collector { name, state, notes } => {
            let state = match state {
                CoverageState::Complete => "complete",
                CoverageState::Partial => "partial",
                CoverageState::Unavailable => "unavailable",
                CoverageState::NotApplicable => "n/a",
            };
            format!("collector {name} {state}: {}", notes.join("; "))
        }
    }
}

pub fn error(e: &FatalError) -> String {
    let mut s = format!("forvi: {}", line(&e.to_string(), 400));
    if let crate::scan::FatalError::Config(crate::config::ConfigError::Invalid { path, issues }) = e
    {
        for i in issues {
            let _ = write!(
                s,
                "\n  {}:{}:{}: {}",
                line(&path.to_string_lossy(), 400),
                i.line,
                i.column,
                line(&i.message, 300)
            );
        }
    }
    if let Some(g) = e.guidance() {
        let _ = write!(s, "\n{}", line(&g, 600));
    }
    s
}

#[cfg(test)]
mod tests {
    use crate::test_support::report;

    pub fn golden(name: &str, actual: &str) {
        let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(name);
        if std::env::var_os("FORVI_BLESS").is_some() {
            std::fs::write(&path, actual).unwrap();
        }
        let expected = std::fs::read_to_string(&path).unwrap_or_default();
        assert!(
            expected == actual,
            "{name} differs; rerun with FORVI_BLESS=1\n{actual}"
        );
    }

    #[test]
    fn golden_text_reports() {
        golden(
            "tests/golden/text-clean.txt",
            &super::report(&report(false), false),
        );
        golden(
            "tests/golden/text-db-cross.txt",
            &super::report(&report(true), false),
        );
        assert!(
            super::report(&report(true), true).contains("\x1b[31;1m"),
            "colour on request"
        );
    }

    #[test]
    fn golden_json_reports_are_the_published_examples() {
        golden(
            "schema/examples/clean.json",
            &(crate::output::json::report(&report(false)) + "\n"),
        );
        golden(
            "schema/examples/db-cross-worktree.json",
            &(crate::output::json::report(&report(true)) + "\n"),
        );
    }
}
