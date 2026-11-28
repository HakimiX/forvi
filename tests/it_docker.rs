//! Opt-in Docker Desktop integration tests (`FORVI_IT_DOCKER=1`).
//!
//! Creates only Compose projects named `forvi-it-<pid>-*` and removes only
//! those, asserting the prefix before every removal.

use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

fn enabled() -> bool {
    std::env::var_os("FORVI_IT_DOCKER").is_some()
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
    std::fs::write(
        dir.join("compose.yaml"),
        // The default bridge network: no per-project network, so the test
        // does not depend on free address pools.
        format!("services:\n  web:\n    image: busybox:latest\n    command: [\"sh\", \"-c\", \"sleep 300\"]\n    network_mode: bridge\n{ports}"),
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
