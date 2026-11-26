//! Hermetic integration tests against the real binary, real Git and real
//! listening processes in disposable directories (testing.md §6).

use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::time::{Duration, Instant};

const CANARY: &str = "CANARY_7c1e";

struct Fixture {
    _dir: tempfile::TempDir,
    root: PathBuf,
    children: Vec<Child>,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        for c in &mut self.children {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

fn git(dir: &Path, args: &[&str]) {
    let st = Command::new("git")
        .current_dir(dir)
        .args(args)
        .env_remove("GIT_DIR")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .unwrap();
    assert!(st.success(), "git {args:?}");
}

fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

impl Fixture {
    /// Primary `app` plus sibling worktrees `app.auth` and `app.pay`.
    fn new(config: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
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
                "init",
            ],
        );
        git(
            &app,
            &["worktree", "add", "-q", "-b", "auth", "../app.auth"],
        );
        git(&app, &["worktree", "add", "-q", "-b", "pay", "../app.pay"]);
        std::fs::write(app.join(".forvi.toml"), config).unwrap();
        Self {
            _dir: dir,
            root,
            children: Vec::new(),
        }
    }

    fn path(&self, wt: &str) -> PathBuf {
        self.root.join(wt)
    }

    fn env(&self, wt: &str, text: &str) {
        std::fs::write(self.path(wt).join(".env"), text).unwrap();
    }

    fn listen(&mut self, cwd: &Path, port: u16) {
        let child = Command::new("/usr/bin/nc")
            .args(["-lk", "127.0.0.1", &port.to_string()])
            .current_dir(cwd)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        self.children.push(child);
        wait_listening(port);
    }

    fn forvi(&self, args: &[&str]) -> Output {
        self.forvi_env(args, &[])
    }

    fn forvi_env(&self, args: &[&str], env: &[(&str, &str)]) -> Output {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_forvi"));
        cmd.args(args)
            .current_dir(self.path("app"))
            .env("NO_COLOR", "1");
        for (k, v) in env {
            cmd.env(k, v);
        }
        cmd.output().unwrap()
    }
}

fn wait_listening(port: u16) {
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(5) {
        if std::net::TcpStream::connect(("127.0.0.1", port)).is_err() {
            std::thread::sleep(Duration::from_millis(20));
            continue;
        }
        return;
    }
    panic!("port {port} never listened");
}

fn json(out: &Output) -> serde_json::Value {
    serde_json::from_slice(&out.stdout)
        .unwrap_or_else(|e| panic!("{e}: {}", String::from_utf8_lossy(&out.stdout)))
}

fn codes(v: &serde_json::Value) -> Vec<String> {
    v["findings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["code"].as_str().unwrap().to_owned())
        .collect()
}

fn assert_no_canary(out: &Output) {
    assert!(!String::from_utf8_lossy(&out.stdout).contains(CANARY));
    assert!(!String::from_utf8_lossy(&out.stderr).contains(CANARY));
}

const PORTS_DB: &str = "version = 1\nworktree_roots = [\"../app.*\"]\n[[ports]]\nname = \"web\"\nenv = \"PORT\"\n[database]\nenv = \"DATABASE_URL\"\n";

fn clean_fixture() -> (Fixture, [u16; 3]) {
    let f = Fixture::new(PORTS_DB);
    let ports = [free_port(), free_port(), free_port()];
    for (i, (wt, db)) in [("app", "main"), ("app.auth", "auth"), ("app.pay", "pay")]
        .iter()
        .enumerate()
    {
        f.env(
            wt,
            &format!(
                "PORT={}\nDATABASE_URL=postgres://u:{CANARY}@localhost:5432/{db}\n",
                ports[i]
            ),
        );
    }
    (f, ports)
}

#[test]
fn clean_scan_exits_zero_and_is_valid_json() {
    let (f, _) = clean_fixture();
    let out = f.forvi(&["doctor", "--json"]);
    let v = json(&out);
    assert_eq!(out.status.code(), Some(0), "{v:#}");
    assert_eq!(v["status"], "pass");
    assert_eq!(v["schema_version"], 1);
    assert_eq!(v["worktrees"].as_array().unwrap().len(), 3);
    assert_no_canary(&out);
    let text = f.forvi(&["doctor"]);
    assert_eq!(text.status.code(), Some(0));
    assert!(String::from_utf8_lossy(&text.stdout).starts_with("Forvi | 3 worktrees"));
    assert!(
        !String::from_utf8_lossy(&text.stdout).contains('\x1b'),
        "no ANSI when not a TTY"
    );
}

#[test]
fn cross_worktree_database_exits_one() {
    let (f, ports) = clean_fixture();
    f.env(
        "app.auth",
        &format!(
            "PORT={}\nDATABASE_URL=postgres://u:{CANARY}@127.0.0.1/pay\n",
            ports[1]
        ),
    );
    let out = f.forvi(&["doctor", "--json"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(codes(&json(&out)).contains(&"DB_CROSS_WORKTREE".to_owned()));
    assert_no_canary(&out);
}

#[test]
fn wrong_owner_is_confirmed_and_own_listener_is_fine() {
    let (mut f, ports) = clean_fixture();
    let (app, pay) = (f.path("app"), f.path("app.pay"));
    f.listen(&app, ports[0]);
    f.listen(&pay.join(".."), free_port()); // unrelated listener outside worktrees
    f.listen(&pay, ports[1]); // pay serves auth's port
    let v = json(&f.forvi(&["doctor", "--json"]));
    let wrong: Vec<_> = v["findings"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|x| x["code"] == "PORT_WRONG_OWNER")
        .collect();
    assert_eq!(wrong.len(), 1, "{v:#}");
    assert_eq!(
        wrong[0]["worktree_ids"],
        serde_json::json!(["app.auth", "app.pay"])
    );
    assert!(
        wrong[0]["evidence"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["type"] == "holder" && e["confirmed"] == true)
    );
    let app_row = v["worktrees"]
        .as_array()
        .unwrap()
        .iter()
        .find(|w| w["id"] == "app")
        .unwrap();
    assert_eq!(app_row["active"], true);
}

#[test]
fn x3_listener_from_removed_nested_worktree_is_an_orphan() {
    let (mut f, _) = clean_fixture();
    let app = f.path("app");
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
    let port = free_port();
    f.listen(&app.join(".claude/worktrees/agent-1"), port);
    git(
        &app,
        &["worktree", "remove", "--force", ".claude/worktrees/agent-1"],
    );
    let v = json(&f.forvi(&["doctor", "--json"]));
    let orphan = v["findings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["code"] == "ORPHAN_PROCESS")
        .unwrap_or_else(|| panic!("{v:#}"));
    assert_eq!(orphan["resource"], format!("listener:127.0.0.1:{port}"));
    let app_row = v["worktrees"]
        .as_array()
        .unwrap()
        .iter()
        .find(|w| w["id"] == "app")
        .unwrap();
    assert_eq!(
        app_row["active"], false,
        "never attributed to the primary worktree"
    );
}

#[test]
fn x5_binder_exits_child_keeps_socket() {
    let (mut f, ports) = clean_fixture();
    // Perl binds in app.auth, forks a child that moves to app.pay, and exits.
    let script = format!(
        "use IO::Socket::INET; my $s = IO::Socket::INET->new(LocalAddr=>'127.0.0.1', LocalPort=>{}, Listen=>5, ReuseAddr=>1) or die; \
         my $pid = fork(); if ($pid == 0) {{ open(STDOUT, '>/dev/null'); open(STDERR, '>/dev/null'); chdir('{}'); sleep 30; exit 0; }} print \"$pid\\n\"; exit 0;",
        ports[1],
        f.path("app.pay").display()
    );
    let out = Command::new("/usr/bin/perl")
        .arg("-e")
        .arg(&script)
        .current_dir(f.path("app.auth"))
        .output()
        .unwrap();
    let child_pid: i32 = String::from_utf8_lossy(&out.stdout).trim().parse().unwrap();
    struct Kill(i32);
    impl Drop for Kill {
        fn drop(&mut self) {
            let _ = Command::new("/bin/kill").arg(self.0.to_string()).status();
        }
    }
    let _guard = Kill(child_pid);
    f.children.clear();
    std::thread::sleep(Duration::from_millis(200));
    let v = json(&f.forvi(&["doctor", "--json"]));
    let wrong = v["findings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["code"] == "PORT_WRONG_OWNER")
        .unwrap_or_else(|| panic!("{v:#}"));
    let holder = wrong["evidence"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["type"] == "holder")
        .unwrap();
    assert_eq!(holder["process"]["pid"], child_pid);
}

#[test]
fn missing_config_exits_two_with_guidance_and_json_error() {
    let f = Fixture::new(PORTS_DB);
    std::fs::remove_file(f.path("app").join(".forvi.toml")).unwrap();
    let out = f.forvi(&["doctor", "--json"]);
    assert_eq!(out.status.code(), Some(2));
    let v = json(&out);
    assert_eq!(v["status"], "error");
    assert_eq!(v["error"]["kind"], "config_not_found");
    assert!(String::from_utf8_lossy(&out.stderr).contains("forvi init"));
}

#[test]
fn invalid_config_lists_every_issue() {
    let f =
        Fixture::new("version = 1\nshared_ports = [0]\n[[ports]]\nname = \"web\"\nenv = \"1X\"\n");
    let out = f.forvi(&["doctor"]);
    assert_eq!(out.status.code(), Some(2));
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(
        err.contains(".forvi.toml:2:") && err.contains(".forvi.toml:5:"),
        "{err}"
    );
}

#[test]
fn required_docker_unavailable_is_incomplete_exit_three() {
    let f = Fixture::new("version = 1\n[compose]\n");
    for wt in ["app", "app.auth", "app.pay"] {
        f.env(
            wt,
            &format!("COMPOSE_PROJECT_NAME={}\n", wt.replace('.', "-")),
        );
    }
    let out = f.forvi_env(
        &["doctor", "--json"],
        &[("DOCKER_HOST", "tcp://127.0.0.1:1")],
    );
    let v = json(&out);
    assert_eq!(out.status.code(), Some(3), "{v:#}");
    assert_eq!(v["status"], "incomplete");
    assert!(codes(&v).contains(&"COLLECTOR_UNAVAILABLE".to_owned()));
}

#[test]
fn stopped_engine_is_complete() {
    let f = Fixture::new("version = 1\n[compose]\n");
    for wt in ["app", "app.auth", "app.pay"] {
        f.env(
            wt,
            &format!("COMPOSE_PROJECT_NAME={}\n", wt.replace('.', "-")),
        );
    }
    let out = f.forvi_env(
        &["doctor", "--json"],
        &[("DOCKER_HOST", "unix:///nonexistent/docker.sock")],
    );
    let v = json(&out);
    if v["coverage"]["docker"]["notes"]
        .to_string()
        .contains("not found")
    {
        return; // docker CLI not installed on this host
    }
    assert_eq!(out.status.code(), Some(0), "{v:#}");
    assert!(
        v["coverage"]["docker"]["notes"]
            .to_string()
            .contains("engine stopped")
    );
}

#[test]
fn inherited_git_dir_and_path_hijack_are_ignored() {
    let (f, _) = clean_fixture();
    let bin = f.path("app").join("bin");
    std::fs::create_dir(&bin).unwrap();
    let marker = f.root.join("hijacked");
    let fake = format!("#!/bin/sh\ntouch '{}'\nexit 1\n", marker.display());
    std::fs::write(bin.join("git"), fake).unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(bin.join("git"), std::fs::Permissions::from_mode(0o755)).unwrap();
    let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap());
    let out = f.forvi_env(
        &["doctor", "--json"],
        &[("PATH", &path), ("GIT_DIR", "/nonexistent")],
    );
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(!marker.exists(), "repository-internal git must never run");
}

#[test]
fn shared_env_file_by_hardlink_and_symlink() {
    let (f, _) = clean_fixture();
    std::fs::remove_file(f.path("app.pay").join(".env")).unwrap();
    std::fs::hard_link(
        f.path("app.auth").join(".env"),
        f.path("app.pay").join(".env"),
    )
    .unwrap();
    let v = json(&f.forvi(&["doctor", "--json"]));
    assert!(codes(&v).contains(&"ENV_FILE_SHARED".to_owned()), "{v:#}");

    let (f, _) = clean_fixture();
    std::fs::remove_file(f.path("app.pay").join(".env")).unwrap();
    std::os::unix::fs::symlink(f.path("app").join(".env"), f.path("app.pay").join(".env")).unwrap();
    let v = json(&f.forvi(&["doctor", "--json"]));
    assert!(codes(&v).contains(&"ENV_FILE_SHARED".to_owned()), "{v:#}");
}

#[test]
fn excluded_worktree_and_unverified_idle_values() {
    let cfg = PORTS_DB.replace(
        "worktree_roots",
        "exclude = [\"../app.pay\"]\nworktree_roots",
    );
    let (f, _) = clean_fixture();
    std::fs::write(f.path("app").join(".forvi.toml"), cfg).unwrap();
    std::fs::write(f.path("app.auth").join(".env"), "PORT=$BASE\n").unwrap();
    let out = f.forvi(&["doctor", "--json"]);
    let v = json(&out);
    assert_eq!(
        out.status.code(),
        Some(0),
        "idle unverified values warn only: {v:#}"
    );
    assert!(codes(&v).contains(&"CONFIG_VALUE_UNVERIFIED".to_owned()));
    let pay = v["worktrees"]
        .as_array()
        .unwrap()
        .iter()
        .find(|w| w["id"] == "app.pay")
        .unwrap();
    assert_eq!(pay["excluded"], "../app.pay");
    let strict = f.forvi(&["doctor", "--strict"]);
    assert_eq!(strict.status.code(), Some(1));
}

#[test]
fn init_and_tui_without_tty() {
    let f = Fixture::new(PORTS_DB);
    std::fs::remove_file(f.path("app").join(".forvi.toml")).unwrap();
    assert_eq!(f.forvi(&["init"]).status.code(), Some(0));
    assert_eq!(
        f.forvi(&["init"]).status.code(),
        Some(2),
        "refuses to overwrite"
    );
    let other = Command::new(env!("CARGO_BIN_EXE_forvi"))
        .arg("init")
        .current_dir(f.path("app.auth"))
        .output()
        .unwrap();
    assert_eq!(other.status.code(), Some(2));
    assert!(!f.path("app.auth").join(".forvi.toml").exists());
    let tui = f.forvi(&["tui"]);
    assert_eq!(tui.status.code(), Some(2));
    let default = f.forvi(&[]);
    assert!(
        String::from_utf8_lossy(&default.stdout).starts_with("Forvi |"),
        "no TTY → doctor"
    );
    assert_eq!(f.forvi(&["--version"]).status.code(), Some(0));
    assert_eq!(f.forvi(&["--bogus"]).status.code(), Some(2));
}

#[test]
fn not_a_repository() {
    let dir = tempfile::tempdir().unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_forvi"))
        .args(["doctor", "--json"])
        .current_dir(dir.path())
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert_eq!(json(&out)["error"]["kind"], "not_a_repository");
}
