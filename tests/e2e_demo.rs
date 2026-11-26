//! Release-gate demonstration of PRD §11 (`FORVI_E2E=1`, needs Docker).
//! Creates and removes only `forvi-it-<pid>-*` Compose projects.

use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};

const CANARY: &str = "CANARY_e2e_51";

struct Env {
    _tmp: tempfile::TempDir,
    root: PathBuf,
    prefix: String,
    projects: Vec<String>,
    listeners: Vec<Child>,
}

impl Drop for Env {
    fn drop(&mut self) {
        for c in &mut self.listeners {
            let _ = c.kill();
            let _ = c.wait();
        }
        for p in &self.projects {
            assert!(p.starts_with("forvi-it-"), "refusing to remove {p}");
            let _ = Command::new("docker")
                .args(["compose", "-p", p, "down", "--timeout", "1"])
                .current_dir(std::env::temp_dir())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
        }
    }
}

fn run(dir: &Path, prog: &str, args: &[&str]) {
    let ok = Command::new(prog)
        .current_dir(dir)
        .args(args)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .unwrap()
        .success();
    assert!(ok, "{prog} {args:?}");
}

fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

impl Env {
    fn p(&self, wt: &str) -> PathBuf {
        self.root.join(wt)
    }
    fn project(&self, name: &str) -> String {
        format!("{}-{name}", self.prefix)
    }
    fn up(&mut self, dir: &Path, project: &str) {
        std::fs::write(dir.join("compose.yaml"), "services:\n  db:\n    image: busybox:latest\n    command: [\"sleep\", \"600\"]\n    network_mode: none\n").unwrap();
        self.projects.push(project.to_owned());
        run(
            dir,
            "docker",
            &["compose", "-p", project, "up", "-d", "--quiet-pull"],
        );
    }
    fn down(&self, project: &str) {
        assert!(project.starts_with("forvi-it-"));
        run(
            &std::env::temp_dir(),
            "docker",
            &["compose", "-p", project, "down", "--timeout", "1"],
        );
    }
    fn listen(&mut self, dir: &Path, port: u16) -> usize {
        let c = Command::new("/usr/bin/nc")
            .args(["-lk", "127.0.0.1", &port.to_string()])
            .current_dir(dir)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        self.listeners.push(c);
        std::thread::sleep(std::time::Duration::from_millis(200));
        self.listeners.len() - 1
    }
    fn stop_listener(&mut self, i: usize) {
        let _ = self.listeners[i].kill();
        let _ = self.listeners[i].wait();
    }
    fn write_env(&self, wt: &str, port: u16, db: &str, project: &str) {
        let text = format!(
            "PORT={port}\nDATABASE_URL=postgresql://dev:{CANARY}@localhost:5432/{db}?sslmode=disable\nCOMPOSE_PROJECT_NAME={project}\n"
        );
        std::fs::write(self.p(wt).join(".env"), text).unwrap();
    }
    fn doctor(&self, extra_env: &[(&str, &str)]) -> (Output, serde_json::Value) {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_forvi"));
        cmd.args(["doctor", "--json"]).current_dir(self.p("app"));
        for (k, v) in extra_env {
            cmd.env(k, v);
        }
        let out = cmd.output().unwrap();
        for stream in [&out.stdout, &out.stderr] {
            assert!(
                !String::from_utf8_lossy(stream).contains(CANARY),
                "credential leaked"
            );
        }
        let text = Command::new(env!("CARGO_BIN_EXE_forvi"))
            .arg("doctor")
            .current_dir(self.p("app"))
            .output()
            .unwrap();
        assert!(
            !String::from_utf8_lossy(&text.stdout).contains(CANARY),
            "credential leaked in text"
        );
        let v = serde_json::from_slice(&out.stdout).unwrap();
        (out, v)
    }
}

fn codes(v: &serde_json::Value) -> Vec<String> {
    v["findings"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| f["severity"] != "info")
        .map(|f| f["code"].as_str().unwrap().to_owned())
        .collect()
}

#[test]
fn prd_section_11_demonstration() {
    if std::env::var_os("FORVI_E2E").is_none() {
        eprintln!("skipped: set FORVI_E2E=1");
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let root = std::fs::canonicalize(tmp.path()).unwrap();
    let mut e = Env {
        _tmp: tmp,
        root,
        prefix: format!("forvi-it-{}", std::process::id()),
        projects: vec![],
        listeners: vec![],
    };
    let app = e.p("app");
    std::fs::create_dir(&app).unwrap();
    run(&app, "git", &["init", "-q", "-b", "main"]);
    run(
        &app,
        "git",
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
    run(
        &app,
        "git",
        &["worktree", "add", "-q", "-b", "auth", "../app.auth"],
    );
    run(
        &app,
        "git",
        &["worktree", "add", "-q", "-b", "pay", "../app.pay"],
    );
    std::fs::write(app.join(".forvi.toml"), "version = 1\nworktree_roots = [\"../app.*\"]\n[[ports]]\nname = \"web\"\nenv = \"PORT\"\n[database]\nenv = \"DATABASE_URL\"\n[compose]\nextra_projects = [\"{project}-*\"]\n").unwrap();
    let ports = [free_port(), free_port(), free_port()];
    let names = [("app", "main"), ("app.auth", "auth"), ("app.pay", "pay")];
    for (i, (wt, n)) in names.iter().enumerate() {
        let project = e.project(n);
        e.write_env(wt, ports[i], &format!("app_{n}"), &project);
        let dir = e.p(wt);
        e.up(&dir, &project);
    }

    // 1. Clean baseline.
    let (out, v) = e.doctor(&[]);
    assert_eq!(out.status.code(), Some(0), "step 1: {v:#}");

    // 2. auth points at pay's database.
    e.write_env("app.auth", ports[1], "app_pay", &e.project("auth"));
    let (out, v) = e.doctor(&[]);
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(codes(&v), vec!["DB_CROSS_WORKTREE"], "step 2: {v:#}");
    e.write_env("app.auth", ports[1], "app_auth", &e.project("auth"));

    // 3a. pay serves auth's port.
    let pay = e.p("app.pay");
    let l = e.listen(&pay, ports[1]);
    let (_, v) = e.doctor(&[]);
    let wrong = v["findings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["code"] == "PORT_WRONG_OWNER")
        .unwrap_or_else(|| panic!("step 3a: {v:#}"));
    assert!(
        wrong["evidence"]
            .as_array()
            .unwrap()
            .iter()
            .any(|x| x["type"] == "holder")
    );
    e.stop_listener(l);
    // 3b. Duplicate port claim, detected separately.
    e.write_env("app.pay", ports[1], "app_pay", &e.project("pay"));
    let (_, v) = e.doctor(&[]);
    let c = codes(&v);
    assert!(
        c.contains(&"PORT_DUPLICATE".into()) && !c.contains(&"PORT_WRONG_OWNER".into()),
        "step 3b: {c:?}"
    );
    e.write_env("app.pay", ports[2], "app_pay", &e.project("pay"));

    // 4a. pay runs auth's Compose project (auth's own stack stopped).
    e.down(&e.project("auth"));
    let other = pay.join("tools");
    std::fs::create_dir(&other).unwrap();
    let auth_project = e.project("auth");
    e.up(&other, &auth_project);
    // 4b. A nested agent worktree leaves a listener and a container behind.
    run(
        &app,
        "git",
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "agent",
            ".claude/worktrees/agent-1",
        ],
    );
    let agent = app.join(".claude/worktrees/agent-1");
    let agent_project = e.project("agent");
    e.up(&agent, &agent_project);
    let leftover = e.listen(&agent, free_port());
    run(
        &app,
        "git",
        &["worktree", "remove", "--force", ".claude/worktrees/agent-1"],
    );
    // 4c. Unrelated stack.
    let unrelated = tempfile::tempdir().unwrap();
    let unrelated_project = e.project("unrelated");
    e.up(unrelated.path(), &unrelated_project);
    let (_, v) = e.doctor(&[]);
    let c = codes(&v);
    for expected in [
        "COMPOSE_PROJECT_MISMATCH",
        "ORPHAN_PROCESS",
        "ORPHAN_CONTAINER",
    ] {
        assert!(
            c.contains(&expected.to_string()),
            "step 4 missing {expected}: {v:#}"
        );
    }
    assert!(
        !v.to_string().contains("unrelated"),
        "unrelated containers ignored"
    );

    // 5. Correct everything manually.
    e.down(&auth_project);
    e.down(&agent_project);
    e.stop_listener(leftover);
    let auth = e.p("app.auth");
    e.up(&auth, &auth_project);
    let (out, v) = e.doctor(&[]);
    assert_eq!(out.status.code(), Some(0), "step 5: {v:#}");

    // 6. Required collector unavailable → partial JSON, exit 3.
    let (out, v) = e.doctor(&[("DOCKER_HOST", "tcp://127.0.0.1:1")]);
    assert_eq!(out.status.code(), Some(3), "step 6: {v:#}");
    assert_eq!(v["status"], "incomplete");
    assert_eq!(v["coverage"]["docker"]["state"], "unavailable");
    assert_eq!(
        v["worktrees"].as_array().unwrap().len(),
        3,
        "partial results remain available"
    );
}
