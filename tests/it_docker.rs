//! Opt-in Docker integration tests (`FORVI_IT_DOCKER=1`).
//!
//! They run against the engine of the current Docker context; select another
//! with `DOCKER_CONTEXT` or `DOCKER_HOST`, which both the `docker` CLI and
//! Forvi honour (`scripts/it-engines.sh` runs every engine in turn).
//!
//! Creates only Compose projects named `forvi-it-<pid>-*` and removes only
//! those, asserting the prefix before every removal.

use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

fn enabled() -> bool {
    if std::env::var_os("FORVI_IT_DOCKER").is_none() {
        return false;
    }
    let engine = Command::new("docker")
        .args([
            "version",
            "--format",
            "{{.Server.Platform.Name}} {{.Server.Version}}",
        ])
        .output()
        .unwrap();
    eprintln!(
        "engine: {} (context {})",
        String::from_utf8_lossy(&engine.stdout).trim(),
        std::env::var("DOCKER_CONTEXT").unwrap_or_else(|_| "current".into())
    );
    true
}

fn prefix() -> String {
    format!("forvi-it-{}", std::process::id())
}

struct Projects(Vec<(String, PathBuf)>);

impl Drop for Projects {
    fn drop(&mut self) {
        for (name, _) in &self.0 {
            assert!(name.starts_with("forvi-it-"), "refusing to remove {name}");
            // Compose v2 finds the project by label; run from a directory
            // that still exists (worktrees may already be deleted).
            let _ = Command::new("docker")
                .args([
                    "compose",
                    "-p",
                    name,
                    "down",
                    "--remove-orphans",
                    "--timeout",
                    "1",
                ])
                .current_dir(std::env::temp_dir())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
        }
    }
}

fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

fn git(dir: &Path, args: &[&str]) {
    assert!(
        Command::new("git")
            .current_dir(dir)
            .args(args)
            .output()
            .unwrap()
            .status
            .success(),
        "git {args:?}"
    );
}

fn compose_up(dir: &Path, project: &str, port: Option<u16>, projects: &mut Projects) {
    let ports = port
        .map(|p| format!("    ports: [\"127.0.0.1:{p}:80\"]\n"))
        .unwrap_or_default();
    // The default bridge network: no per-project network, so the test does
    // not depend on free address pools.
    let service =
        format!("    command: [\"sh\", \"-c\", \"sleep 300\"]\n    network_mode: bridge\n{ports}");
    compose_service(dir, project, &service, projects);
}

fn compose_service(dir: &Path, project: &str, service: &str, projects: &mut Projects) {
    std::fs::write(
        dir.join("compose.yaml"),
        format!("services:\n  web:\n    image: busybox:latest\n{service}"),
    )
    .unwrap();
    projects.0.push((project.to_owned(), dir.to_path_buf()));
    let ok = Command::new("docker")
        .args(["compose", "-p", project, "up", "-d", "--quiet-pull"])
        .current_dir(dir)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .unwrap()
        .success();
    assert!(ok, "compose up {project}");
}

#[test]
fn compose_attribution_orphans_and_secondary_stacks() {
    if !enabled() {
        eprintln!("skipped: set FORVI_IT_DOCKER=1");
        return;
    }
    let p = prefix();
    let tmp = tempfile::tempdir().unwrap();
    let root = std::fs::canonicalize(tmp.path()).unwrap();
    let app = root.join("app");
    std::fs::create_dir(&app).unwrap();
    git(&app, &["init", "-q", "-b", "main"]);
    git(
        &app,
        &[
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "i",
        ],
    );
    git(
        &app,
        &["worktree", "add", "-q", "-b", "auth", "../app.auth"],
    );
    git(
        &app,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "agent",
            ".claude/worktrees/agent-1",
        ],
    );
    let auth = root.join("app.auth");
    let agent = app.join(".claude/worktrees/agent-1");

    let web_port = free_port();
    std::fs::write(
        app.join(".forvi.toml"),
        "version = 1\n[[ports]]\nname = \"web\"\nenv = \"PORT\"\n[compose]\nextra_projects = [\"{project}-*\"]\n",
    )
    .unwrap();
    std::fs::write(
        app.join(".env"),
        format!("PORT={web_port}\nCOMPOSE_PROJECT_NAME={p}-main\n"),
    )
    .unwrap();
    std::fs::write(
        auth.join(".env"),
        format!("PORT={}\nCOMPOSE_PROJECT_NAME={p}-auth\n", free_port()),
    )
    .unwrap();

    let mut projects = Projects(Vec::new());
    // auth runs its primary and a secondary test stack (H3).
    compose_up(&auth, &format!("{p}-auth"), None, &mut projects);
    compose_up(&auth, &format!("{p}-auth-test-1f2e"), None, &mut projects);
    // auth also runs main's project, publishing main's port.
    let mismatch_dir = auth.join("other");
    std::fs::create_dir(&mismatch_dir).unwrap();
    compose_up(
        &mismatch_dir,
        &format!("{p}-main"),
        Some(web_port),
        &mut projects,
    );
    // A stack from the nested agent worktree, which is then removed.
    compose_up(&agent, &format!("{p}-agent"), None, &mut projects);
    git(
        &app,
        &["worktree", "remove", "--force", ".claude/worktrees/agent-1"],
    );
    // An unrelated stack outside the repository.
    let unrelated = tempfile::tempdir().unwrap();
    compose_up(
        unrelated.path(),
        &format!("{p}-unrelated"),
        None,
        &mut projects,
    );

    let out = Command::new(env!("CARGO_BIN_EXE_forvi"))
        .args(["doctor", "--json"])
        .current_dir(&app)
        .output()
        .unwrap();
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let findings = v["findings"].as_array().unwrap();
    let with = |code: &str| {
        findings
            .iter()
            .filter(|f| f["code"] == code)
            .collect::<Vec<_>>()
    };

    assert_eq!(v["coverage"]["docker"]["state"], "complete", "{v:#}");
    let mismatch = with("COMPOSE_PROJECT_MISMATCH");
    assert_eq!(mismatch.len(), 1, "{v:#}");
    assert_eq!(mismatch[0]["worktree_ids"][0], "app.auth");
    let wrong = with("PORT_WRONG_OWNER");
    assert_eq!(
        wrong.len(),
        1,
        "published port joined to the container: {v:#}"
    );
    assert_eq!(wrong[0]["confidence"], "confirmed");
    let orphans = with("ORPHAN_CONTAINER");
    assert_eq!(orphans.len(), 1, "{v:#}");
    assert!(
        orphans[0]["resource"]
            .as_str()
            .unwrap()
            .contains(&format!("{p}-agent"))
    );
    let errors: Vec<_> = findings
        .iter()
        .filter(|f| f["severity"] == "error")
        .map(|f| f["code"].as_str().unwrap())
        .collect();
    assert!(
        !errors.contains(&"COMPOSE_DUPLICATE"),
        "secondary stack is not an error: {errors:?}"
    );
    assert!(
        !out.stdout.windows(9).any(|w| w == b"unrelated"),
        "unrelated stack ignored"
    );
}

/// Listening ports on the host, from netstat (TCP, any address).
fn host_listens(port: u16) -> bool {
    let out = Command::new("/usr/sbin/netstat")
        .args(["-an", "-p", "tcp"])
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout).lines().any(|l| {
        l.contains("LISTEN")
            && l.split_whitespace()
                .nth(3)
                .is_some_and(|a| a.ends_with(&format!(".{port}")))
    })
}

/// A host-networked container's port is forwarded to the Mac by the engine's
/// forwarder but published by no container: it must stay unknown, never be
/// attributed to the worktree the engine was started from (architecture D15).
#[test]
fn unpublished_forwarded_port_is_never_attributed() {
    if !enabled() {
        eprintln!("skipped: set FORVI_IT_DOCKER=1");
        return;
    }
    let p = prefix();
    let tmp = tempfile::tempdir().unwrap();
    let app = std::fs::canonicalize(tmp.path()).unwrap().join("app");
    std::fs::create_dir(&app).unwrap();
    git(&app, &["init", "-q", "-b", "main"]);
    let port = free_port();
    std::fs::write(
        app.join(".forvi.toml"),
        "version = 1\n[[ports]]\nname = \"web\"\nenv = \"PORT\"\n",
    )
    .unwrap();
    std::fs::write(app.join(".env"), format!("PORT={port}\n")).unwrap();
    let mut projects = Projects(Vec::new());
    let host = app.join("host");
    std::fs::create_dir(&host).unwrap();
    compose_service(
        &host,
        &format!("{p}-host"),
        &format!(
            "    command: [\"nc\", \"-lk\", \"-p\", \"{port}\", \"-e\", \"true\"]\n    network_mode: host\n"
        ),
        &mut projects,
    );
    let forwarded = (0..40).any(|_| {
        std::thread::sleep(std::time::Duration::from_millis(250));
        host_listens(port)
    });
    if !forwarded {
        eprintln!("skipped: this engine does not forward host-networked ports to the Mac");
        return;
    }
    let out = Command::new(env!("CARGO_BIN_EXE_forvi"))
        .args(["doctor", "--json"])
        .current_dir(&app)
        .output()
        .unwrap();
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let on_port: Vec<&serde_json::Value> = v["findings"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| {
            f["resource"]
                .as_str()
                .is_some_and(|r| r.ends_with(&format!(":{port}")))
        })
        .collect();
    assert!(!on_port.is_empty(), "{v:#}");
    for f in on_port {
        assert_eq!(f["code"], "PORT_OWNER_UNKNOWN", "{v:#}");
        assert!(
            f["observed"]["text"]
                .as_str()
                .unwrap()
                .contains("port forwarder"),
            "{v:#}"
        );
    }
}
