//! End-to-end on Windows: cards run in session hosts (ConPTY) that outlive the daemon.
//! The fake agents are Node scripts behind a `.cmd` launcher, as npm installs them.
#![cfg(windows)]

mod common;

use std::path::Path;
use std::time::{Duration, Instant};

use common::*;
use muster_proto::ErrorCode;
use serde_json::{json, Value};

/// Puts a fake agent on the daemon's PATH the way `npm install -g` does.
fn install(env: &Env, name: &str, script: &str) {
    let bin = env.root.join("bin");
    let pkg = bin.join("node_modules").join(name);
    std::fs::create_dir_all(&pkg).unwrap();
    std::fs::write(pkg.join("cli.js"), script).unwrap();
    std::fs::write(bin.join(name), "#!/bin/sh\necho the wrong one\n").unwrap();
    let launcher = format!(
        "@ECHO off\r\nSETLOCAL\r\nCALL :find_dp0\r\nSET \"_prog=node\"\r\n\r\nendLocal & goto #_undefined_# 2>NUL || \
         title %COMSPEC% & \"%_prog%\"  \"%dp0%\\node_modules\\{name}\\cli.js\" %*\r\n"
    );
    std::fs::write(bin.join(format!("{name}.cmd")), launcher).unwrap();
}

async fn project(c: &mut Client, env: &Env) -> (String, String) {
    let p = c.call("project.add", json!({"path": env.root.join("project")})).await.unwrap()["project"].clone();
    assert!(!p["path"].as_str().unwrap().starts_with(r"\\?\"), "{p}");
    let pid = p["id"].as_str().unwrap().to_string();
    let board = c.call("board.get", json!({"projectId": pid})).await.unwrap();
    (pid, board["columns"][0]["id"].as_str().unwrap().to_string())
}

async fn start(c: &mut Client, pid: &str, col: &str, agent: &str, prompt: Option<&str>) -> Value {
    let mut p = json!({"projectId": pid, "columnId": col, "agentId": agent, "start": true});
    if let Some(t) = prompt {
        p["prompt"] = json!(t);
    }
    c.call("card.create", p).await.unwrap()["card"].clone()
}

async fn wait_card(c: &mut Client, card: &str, what: &str, pred: impl Fn(&Value) -> bool) -> Value {
    let deadline = Instant::now() + TIMEOUT;
    loop {
        let k = c.call("card.get", json!({"id": card})).await.unwrap()["card"].clone();
        if pred(&k) {
            return k;
        }
        assert!(Instant::now() < deadline, "never {what}: {k}\n{}", String::from_utf8_lossy(&c.output));
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

async fn type_line(c: &mut Client, card: &str, line: &str) {
    c.call("term.write", json!({"cardId": card, "data": format!("{line}\r")})).await.unwrap();
}

fn alive(pid: u32) -> bool {
    muster_core::win::created(pid).is_some()
}

#[tokio::test(flavor = "current_thread")]
async fn a_session_survives_the_daemon() {
    let mut env = Env::new();
    let port = env.start_daemon();
    let mut c = Client::connect(port, &env.home).await;

    let second = muster_command(env!("CARGO_BIN_EXE_musterd")).env("MUSTER_HOME", &env.home).output().unwrap();
    assert!(!second.status.success());
    assert!(String::from_utf8_lossy(&second.stderr).contains("already running"));

    let (pid, col) = project(&mut c, &env).await;
    let card = start(&mut c, &pid, &col, "shell", None).await;
    let id = card["id"].as_str().unwrap().to_string();
    assert_eq!((card["status"].as_str(), card["hasSession"].as_bool()), (Some("running"), Some(true)));

    assert_eq!(c.attach(&id, 80, 24).await, json!({"cols": 80, "rows": 24}));
    // The arithmetic makes the output differ from the typed echo.
    type_line(&mut c, &id, r#"echo "id=$env:MUSTER_CARD_ID"; echo "home=[$env:MUSTER_HOME]"; echo "hello-$(6*7) é""#)
        .await;
    c.wait_output("hello-42 é").await;
    let out = String::from_utf8_lossy(&c.output).into_owned();
    assert!(out.contains(&format!("id={id}")) && out.contains("home=[]"), "{out:?}");

    // The size is the smaller of two viewers', also for the program.
    let mut c2 = Client::connect(port, &env.home).await;
    assert_eq!(c2.attach(&id, 70, 30).await, json!({"cols": 70, "rows": 24}));
    c2.wait_output("hello-42").await;
    type_line(&mut c2, &id, r#"echo "w=$([Console]::WindowWidth)!""#).await;
    c2.wait_output("w=70!").await;
    drop(c2);

    env.crash_daemon();
    drop(c);
    let hosts = env.hosts();
    assert_eq!(hosts.len(), 1);
    assert!(alive(hosts[0]), "the session died with the daemon");

    let port = env.start_daemon();
    let mut c = Client::connect(port, &env.home).await;
    let k = c.call("card.get", json!({"id": id})).await.unwrap()["card"].clone();
    assert_eq!((k["status"].as_str(), k["hasSession"].as_bool()), (Some("running"), Some(true)));
    c.attach(&id, 80, 24).await;
    c.wait_output("hello-42 é").await;
    type_line(&mut c, &id, r#"echo "still-$(40+2)""#).await;
    c.wait_output("still-42").await;

    // Ctrl+C reaches the program.
    type_line(&mut c, &id, "ping -t 127.0.0.1").await;
    c.wait_output("127.0.0.1:").await;
    c.call("term.write", json!({"cardId": id, "data": "\u{3}"})).await.unwrap();
    // PowerShell throws away what is typed before its prompt is back.
    c.wait_output("Control-C").await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    type_line(&mut c, &id, r#"echo "after-$(1+2)""#).await;
    c.wait_output("after-3").await;

    type_line(&mut c, &id, "exit 5").await;
    assert_eq!(c.wait_event("session.exit", &id).await["exitCode"], 5);
    let k = c.call("card.get", json!({"id": id})).await.unwrap()["card"].clone();
    assert_eq!((k["status"].as_str(), k["hasSession"].as_bool()), (Some("exited"), Some(false)));
    assert_eq!(k["failedExit"]["code"], 5, "{k}");
    assert!(k["failedExit"]["output"].as_str().unwrap().contains("after-3"), "{k}");

    // Started again, then deleted: nothing stays behind.
    let k = c.call("card.start", json!({"id": id})).await.unwrap()["card"].clone();
    assert_eq!(k["status"], "running");
    let host = env.hosts()[0];
    c.call("card.delete", json!({"id": id})).await.unwrap_err();
    c.call("card.delete", json!({"id": id, "killSession": true})).await.unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while alive(host) {
        assert!(Instant::now() < deadline, "the session host is still there");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(env.hosts().is_empty());
}

#[tokio::test(flavor = "current_thread")]
async fn a_lost_session_comes_back_with_its_text() {
    let mut env = Env::new();
    env.env.push(("MUSTER_SCROLLBACK_MS".into(), "200".into()));
    let port = env.start_daemon();
    let mut c = Client::connect(port, &env.home).await;
    let (pid, col) = project(&mut c, &env).await;
    let id = start(&mut c, &pid, &col, "shell", None).await["id"].as_str().unwrap().to_string();
    // Unattached input goes in as well.
    type_line(&mut c, &id, r#"1..60 | % { "row-$($_ * 2)-end" }"#).await;
    let saved = env.home.join("scrollback").join(format!("{id}.ans"));
    let deadline = Instant::now() + TIMEOUT;
    while !std::fs::read_to_string(&saved).is_ok_and(|t| t.contains("row-120-end") && t.contains("row-2-end")) {
        assert!(Instant::now() < deadline, "the text was not saved");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    // As a restart of the computer would do it.
    let out = std::process::Command::new("taskkill").args(["/f", "/t", "/pid", &env.hosts()[0].to_string()]).output();
    assert!(out.unwrap().status.success());
    wait_card(&mut c, &id, "restorable", |k| k["restorable"] == true).await;
    c.call("card.start", json!({"id": id})).await.unwrap();
    c.attach(&id, 100, 30).await;
    c.wait_output("restored after the session was lost").await;
    assert!(String::from_utf8_lossy(&c.output).contains("row-120-end"));
    type_line(&mut c, &id, r#"echo "new-$(3*3)""#).await;
    c.wait_output("new-9").await;
}

#[tokio::test(flavor = "current_thread")]
async fn worktree_setup_runs_first() {
    let mut env = Env::new();
    let port = env.start_daemon();
    let repo = env.root.join("project");
    for args in [
        vec!["init", "-q", "-b", "main"],
        vec!["-c", "user.email=t@t", "-c", "user.name=t", "commit", "-q", "--allow-empty", "-m", "init"],
    ] {
        assert!(std::process::Command::new("git").arg("-C").arg(&repo).args(&args).status().unwrap().success());
    }
    let mut c = Client::connect(port, &env.home).await;
    let (pid, col) = project(&mut c, &env).await;
    let bad = "echo \"SETUP $env:MUSTER_BRANCH $((Get-Location).Path)\"\ncmd /c exit 3\n";
    c.call("project.update", json!({"id": pid, "worktreeSetup": bad})).await.unwrap();
    let card = c
        .call(
            "card.create",
            json!({"projectId": pid, "columnId": col, "agentId": "shell", "worktree": {"branch": "feat/x"}, "start": true}),
        )
        .await
        .unwrap()["card"]
        .clone();
    let id = card["id"].as_str().unwrap().to_string();
    let cwd = card["cwd"].as_str().unwrap().to_string();
    assert!(Path::new(&cwd).join(".git").exists());
    c.attach(&id, 200, 30).await;
    c.wait_output("SETUP feat/x").await;
    let k = wait_card(&mut c, &id, "failed setup", |k| k["setup"]["state"] == "failed").await;
    assert_eq!(k["setup"]["exitCode"], 3, "{k}");
    c.wait_output("worktree setup failed (exit 3)").await;
    type_line(&mut c, &id, r#"echo "fix-$(2+2)""#).await;
    c.wait_output("fix-4").await;

    c.call("session.kill", json!({"cardId": id})).await.unwrap();
    c.call("project.update", json!({"id": pid, "worktreeSetup": "echo FIXED"})).await.unwrap();
    c.call("card.start", json!({"id": id})).await.unwrap();
    wait_card(&mut c, &id, "set up", |k| k["setup"]["state"] != "running" && k["setup"]["state"] != "failed").await;
    c.attach(&id, 120, 30).await;
    type_line(&mut c, &id, r#"echo "ready-$(5+5)""#).await;
    c.wait_output("ready-10").await;
}

const FAKE_CLAUDE: &str = r#"
const { spawnSync } = require("node:child_process");
const fs = require("node:fs");
const a = process.argv.slice(2);
const opt = (n) => a[a.indexOf(n) + 1];
const settings = JSON.parse(fs.readFileSync(opt("--settings"), "utf8"));
const hook = settings.hooks.Stop[0].hooks[0].command;
console.log("PROMPT " + JSON.stringify(a[a.length - 1]));
console.log("HOOK " + hook);
const run = (args, input) => spawnSync(hook, args, { input: JSON.stringify(input) }).stdout.toString();
require("node:readline").createInterface({ input: process.stdin }).on("line", (line) => {
  const [cmd, event, wait] = line.trim().split(" ");
  const base = { session_id: opt("--session-id"), cwd: process.cwd(), hook_event_name: event };
  if (cmd === "ev") { run(["hook", event], { ...base, prompt: "x", source: "startup" }); console.log("SENT-" + event); }
  if (cmd === "ask") {
    const p = { ...base, hook_event_name: "PermissionRequest", tool_name: "Bash", tool_input: { command: "touch x" }, permission_suggestions: [] };
    console.log("DECISION " + run(["hook", "PermissionRequest", "--wait", "30"], p).trim());
  }
  if (cmd === "status") {
    // As Claude Code runs it: through a shell.
    const bash = process.env.TEST_BASH;
    const r = bash ? spawnSync(bash, ["-c", settings.statusLine.command], { input: "{}" })
                   : spawnSync("powershell", ["-NoProfile", "-Command", settings.statusLine.command], { input: "{}" });
    console.log("STATUS-" + r.status + r.stderr);
  }
  if (cmd === "cli") {
    const r = spawnSync(process.env.MUSTER_CLI, ["notes", "set", "from the card"]);
    console.log("CLI-" + r.status + r.stderr);
  }
});
"#;

#[tokio::test(flavor = "current_thread")]
async fn claude_from_npm_reports_through_hooks() {
    let mut env = Env::new();
    env.env.push(("MUSTER_HOOK_BIN".into(), hook_bin().to_string_lossy().into_owned()));
    env.env.push(("MUSTER_CLI_BIN".into(), cli_bin().to_string_lossy().into_owned()));
    if let Some(b) = muster_core::winhost::launch::git_bash() {
        env.env.push(("TEST_BASH".into(), b.to_string_lossy().into_owned()));
    }
    install(&env, "claude", FAKE_CLAUDE);
    let port = env.start_daemon();
    let mut c = Client::connect(port, &env.home).await;
    let installed = |list: Value, id: &str| {
        list["agents"].as_array().unwrap().iter().find(|a| a["id"] == id).unwrap()["installed"] == true
    };
    assert!(installed(c.call("agent.list", json!({})).await.unwrap(), "claude"));
    // One installed while the daemon runs is found too.
    if !installed(c.call("agent.list", json!({})).await.unwrap(), "qwen") {
        install(&env, "qwen", "");
        assert!(installed(c.call("agent.list", json!({})).await.unwrap(), "qwen"));
    }
    let (pid, col) = project(&mut c, &env).await;
    // Everything a batch file would spoil.
    let prompt = "50% of \"it\" & 100%PATH%\nsecond ^line \\";
    let id = start(&mut c, &pid, &col, "claude", Some(prompt)).await["id"].as_str().unwrap().to_string();
    c.attach(&id, 200, 30).await;
    c.wait_output(&format!("PROMPT {}", serde_json::to_string(prompt).unwrap())).await;

    type_line(&mut c, &id, "ev SessionStart").await;
    wait_card(&mut c, &id, "idle", |k| k["status"] == "idle").await;
    type_line(&mut c, &id, "ev UserPromptSubmit").await;
    wait_card(&mut c, &id, "running", |k| k["status"] == "running").await;
    type_line(&mut c, &id, "ask").await;
    let k = wait_card(&mut c, &id, "needs_you", |k| k["status"] == "needs_you").await;
    let rid = k["pendingApproval"]["requestId"].as_str().expect("answerable").to_string();
    c.call("approval.answer", json!({"cardId": id, "requestId": rid, "decision": "allow"})).await.unwrap();
    c.wait_output(r#""behavior":"allow""#).await;
    type_line(&mut c, &id, "status").await;
    c.wait_output("STATUS-0").await;
    type_line(&mut c, &id, "cli").await;
    c.wait_output("CLI-0").await;
    let k = c.call("card.get", json!({"id": id})).await.unwrap()["card"].clone();
    assert_eq!(k["notes"], "from the card");
    type_line(&mut c, &id, "ev Stop").await;
    wait_card(&mut c, &id, "done", |k| k["status"] == "done").await;

    // The hooks find the next daemon too, on its new port.
    env.crash_daemon();
    drop(c);
    let port = env.start_daemon();
    let mut c = Client::connect(port, &env.home).await;
    type_line(&mut c, &id, "ev UserPromptSubmit").await;
    wait_card(&mut c, &id, "running again", |k| k["status"] == "running").await;
}

#[tokio::test(flavor = "current_thread")]
async fn a_quiet_terminal_is_idle_until_it_prints() {
    let mut env = Env::new();
    env.env.push(("MUSTER_QUIET_MS".into(), "1000".into()));
    let port = env.start_daemon();
    let mut c = Client::connect(port, &env.home).await;
    let (pid, col) = project(&mut c, &env).await;
    let id = start(&mut c, &pid, &col, "shell", None).await["id"].as_str().unwrap().to_string();
    wait_card(&mut c, &id, "idle", |k| k["status"] == "idle").await;
    type_line(&mut c, &id, "echo hi").await;
    wait_card(&mut c, &id, "running", |k| k["status"] == "running").await;
    wait_card(&mut c, &id, "idle again", |k| k["status"] == "idle").await;
}

#[tokio::test(flavor = "current_thread")]
async fn the_app_can_stop_the_daemon_and_the_log_rotates() {
    let mut env = Env::new();
    env.env.push(("MUSTER_LOG_MAX_BYTES".into(), "100000".into()));
    let log = env.root.join("musterd.log");
    std::fs::write(&log, "x".repeat(200_000)).unwrap();
    env.log_file = Some(log.clone());
    env.start_daemon();
    assert!(env.root.join("musterd.log.1").exists());
    let text = std::fs::read_to_string(&log).unwrap();
    assert!(text.len() < 100_000 && text.contains("listening on"), "{text}");

    let mut d = env.daemon.take().unwrap();
    // What the installer runs; the app does the same.
    let stop =
        muster_command(env!("CARGO_BIN_EXE_musterd")).arg("stop").env("MUSTER_HOME", &env.home).status().unwrap();
    assert!(stop.success());
    let deadline = Instant::now() + Duration::from_secs(10);
    let status = loop {
        if let Some(s) = d.try_wait().unwrap() {
            break s;
        }
        assert!(Instant::now() < deadline, "the daemon did not stop");
        tokio::time::sleep(Duration::from_millis(20)).await;
    };
    assert!(status.success());
    assert!(!env.home.join("daemon.json").exists(), "it left in good order");
}

#[tokio::test(flavor = "current_thread")]
async fn files_are_shown_with_slashes_and_only_from_here() {
    let mut env = Env::new();
    let port = env.start_daemon();
    let mut c = Client::connect(port, &env.home).await;
    let (pid, col) = project(&mut c, &env).await;
    let dir = env.root.join("project").join("src");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("a.rs"), "fn a() {}\n").unwrap();
    std::fs::write(env.root.join("secret.txt"), "x").unwrap();
    let card = c.call("card.create", json!({"projectId": pid, "columnId": col, "agentId": "shell"})).await.unwrap();
    let id = card["card"]["id"].as_str().unwrap().to_string();
    let abs = dir.join("a.rs").to_string_lossy().into_owned();
    let url = format!("file:///{}", abs.replace('\\', "/"));
    for p in [r"src\a.rs", "src/a.rs", "a.rs", &abs, &url] {
        let f = c.call("card.file", json!({"id": id, "path": p})).await.unwrap();
        assert_eq!((f["path"].as_str(), f["content"].as_str()), (Some("src/a.rs"), Some("fn a() {}\n")), "{p}");
    }
    let e = c.call("card.file", json!({"id": id, "path": r"..\secret.txt"})).await.unwrap_err();
    assert!(matches!(e.code, ErrorCode::Invalid | ErrorCode::NotFound), "{e:?}");
    // Refused before Windows is asked, which would contact the other computer.
    for p in [
        r"\\server\share\x",
        "//server/share/x",
        r"\\?\C:\Windows\win.ini",
        r"\??\UNC\server\share\x",
        "file:////server/share/x",
        r"~/\\server\share\x",
        "~///server/share/x",
        r"~\\\server\share\x",
    ] {
        let e = c.call("card.file", json!({"id": id, "path": p})).await.unwrap_err();
        assert!(e.msg.contains("other computers"), "{p}: {e:?}");
    }
}

/// A data folder others may read, as `MUSTER_HOME` outside the user's profile can be.
#[tokio::test(flavor = "current_thread")]
async fn the_data_folder_is_closed_to_other_users() {
    let mut env = Env::new();
    std::fs::write(env.home.join("token"), "0123456789abcdef").unwrap();
    for p in [env.home.clone(), env.home.join("token")] {
        let grant = if p.is_dir() { "*S-1-1-0:(OI)(CI)F" } else { "*S-1-1-0:F" };
        let out = std::process::Command::new("icacls").arg(&p).args(["/grant", grant]).output().unwrap();
        assert!(out.status.success(), "{out:?}");
        assert!(muster_core::win::access_list(&p).unwrap().contains(";;;WD)"));
    }
    let port = env.start_daemon();
    Client::connect(port, &env.home).await;
    let token = || std::fs::read_to_string(env.home.join("token")).unwrap();
    let first = token();
    assert_ne!(first, "0123456789abcdef", "others may have read it");
    for name in ["", "token", "daemon.json", "muster.db", "host"] {
        let p = if name.is_empty() { env.home.clone() } else { env.home.join(name) };
        let acl = muster_core::win::access_list(&p).unwrap();
        // The user, SYSTEM and the administrators; nobody else.
        assert_eq!(acl.matches("(A;").count(), 3, "{name}: {acl}");
        assert!(acl.contains(";;;SY)") && acl.contains(";;;BA)"), "{name}: {acl}");
    }
    let read = |env: &Env| std::fs::read_to_string(env.home.join("token")).unwrap();
    // Only that once.
    env.crash_daemon();
    env.start_daemon();
    assert_eq!(read(&env), first);
    // A start that was cut off halfway is finished by the next.
    env.crash_daemon();
    std::fs::write(env.home.join("closing"), "").unwrap();
    env.start_daemon();
    assert_ne!(read(&env), first);
    assert!(!env.home.join("closing").exists());
    // Links others left there are not written through. (Making one needs developer mode.)
    env.crash_daemon();
    let mine = env.root.join("mine.txt");
    std::fs::write(&mine, "keep").unwrap();
    std::fs::remove_file(env.home.join("token")).unwrap();
    let link = |name: &str| std::os::windows::fs::symlink_file(&mine, env.home.join(name)).is_ok();
    if link("closing") && link("token") {
        env.start_daemon();
        assert_eq!(std::fs::read_to_string(&mine).unwrap(), "keep");
        assert!(!env.home.join("token").is_symlink() && !env.home.join("closing").is_symlink());
    } else {
        eprintln!("links could not be made: that part was not tested");
    }
}
