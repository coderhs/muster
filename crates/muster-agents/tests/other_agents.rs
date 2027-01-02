//! Codex, Cursor and opencode adapters against captured (sanitised) data.

use std::path::{Path, PathBuf};

use muster_agents::*;

fn fixture(p: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(p)
}

fn kinds(evs: &[NormalizedEvent]) -> Vec<String> {
    evs.iter().map(|e| serde_json::to_value(&e.kind).unwrap()["type"].as_str().unwrap().to_string()).collect()
}

#[test]
fn codex_unauthenticated_rollout_gives_turn_events() {
    let c = Codex::default();
    let path = fixture("codex/rollout-unauthenticated.jsonl");
    let (evs, next) = c.log_events("c1", &path, 0).unwrap();
    assert_eq!(next, std::fs::metadata(&path).unwrap().len());
    let k = kinds(&evs);
    assert_eq!(
        k.iter().filter(|k| *k != "usage").collect::<Vec<_>>(),
        ["sessionStarted", "turnStarted", "other", "turnFinished"]
    );
    // `turn_context` names the model of the turn.
    assert!(evs
        .iter()
        .any(|e| matches!(&e.kind, AgentEvent::Usage { usage } if usage.model_id.as_deref() == Some("gpt-5.5"))));
    assert_eq!(evs[0].session_id.as_deref(), Some("01a1d62d-87bc-7362-9c96-9e709c4ef64f"));
    let mut t = StatusTracker::new(0);
    let statuses: Vec<AgentStatus> = evs
        .iter()
        .flat_map(|e| t.apply(e))
        .filter_map(|c| match c {
            TrackerChange::Status { to, .. } => Some(to),
            _ => None,
        })
        .collect();
    assert_eq!(statuses, [AgentStatus::Running, AgentStatus::Done]);
    // nothing new after the end
    assert!(c.log_events("c1", &path, next).unwrap().0.is_empty());
    assert_eq!(c.turn_state(&path).unwrap(), TurnState::Ended);
    // the only user message is the prompt; developer/context items are skipped
    let page = c.read_chat(&path, None, 50).unwrap();
    assert_eq!(page.messages.len(), 1);
    assert_eq!(page.messages[0].parts, [ChatPart::Text { text: "reply ok".into() }]);
}

#[test]
fn codex_redacted_rollout_chat_usage_and_limits() {
    let c = Codex::default();
    let path = fixture("codex/rollout-redacted.jsonl");
    let page = c.read_chat(&path, None, 500).unwrap();
    let roles: Vec<ChatRole> = page.messages.iter().map(|m| m.role).collect();
    assert!(roles.contains(&ChatRole::User) && roles.contains(&ChatRole::Assistant) && roles.contains(&ChatRole::Tool));
    let calls: Vec<&ChatPart> =
        page.messages.iter().flat_map(|m| &m.parts).filter(|p| matches!(p, ChatPart::ToolCall { .. })).collect();
    assert!(!calls.is_empty());
    assert!(calls
        .iter()
        .any(|p| matches!(p, ChatPart::ToolCall { summary, .. } if summary.ends_with(": echo redacted"))));
    // paging in small pages gives the same messages
    let mut all = Vec::new();
    let mut before = None;
    loop {
        let p = c.read_chat(&path, before, 2).unwrap();
        all.splice(0..0, p.messages);
        match p.older {
            Some(o) => before = Some(o),
            None => break,
        }
    }
    assert_eq!(all, page.messages);

    let ctx = c.context_usage(&path).unwrap().unwrap();
    assert!(ctx.used_tokens > 0);
    assert_eq!(ctx.window_tokens, Some(258_400));

    let (evs, _) = c.log_events("c1", &path, 0).unwrap();
    let usage = evs
        .iter()
        .rev()
        .find_map(|e| match &e.kind {
            AgentEvent::Usage { usage } => usage.rate_limits.clone(),
            _ => None,
        })
        .unwrap();
    assert_eq!(usage.windows[0].name, "primary");
    assert!(usage.windows[0].window_minutes.is_some());
    assert!(usage.windows[0].resets_at_ms.unwrap() > 1_700_000_000_000);
    let k = kinds(&evs);
    assert!(k.contains(&"toolStarted".to_string()) && k.contains(&"toolFinished".to_string()));
}

#[test]
fn codex_find_session_by_cwd_and_time() {
    let home = std::env::temp_dir().join(format!("muster-codex-home-{}", std::process::id()));
    let day = home.join("sessions/2026/11/14");
    std::fs::create_dir_all(&day).unwrap();
    let id = "01a1d62d-87bc-7362-9c96-9e709c4ef64f";
    let f = day.join(format!("rollout-2026-11-14T00-01-10-{id}.jsonl"));
    // written fresh (a copy may keep the fixture's timestamps)
    std::fs::write(&f, std::fs::read(fixture("codex/rollout-unauthenticated.jsonl")).unwrap()).unwrap();
    let c = Codex { program: "codex".into(), home: home.clone() };
    let cwd = Path::new("/Users/user/sandbox/aiterm/target/muster-test-r2-15155");
    let found = c.find_session(cwd, now_ms() - 60_000).unwrap();
    assert_eq!(found.session_id, id);
    assert_eq!(found.transcript.as_deref(), Some(f.as_path()));
    assert!(c.find_session(Path::new("/elsewhere"), 0).is_none());
    assert!(c.find_session(cwd, now_ms() + 3_600_000).is_none(), "older than the launch");
    assert_eq!(c.transcript_path(id, cwd).as_deref(), Some(f.as_path()));
    let _ = std::fs::remove_dir_all(home);
}

fn cursor_envelopes() -> Vec<HookEnvelope> {
    std::fs::read_to_string(fixture("cursor/events-interactive.jsonl"))
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

#[test]
fn cursor_hook_events_and_status() {
    let c = Cursor::default();
    let evs: Vec<NormalizedEvent> = cursor_envelopes().iter().flat_map(|e| c.normalize(e, 1)).collect();
    let k: Vec<String> = kinds(&evs).into_iter().filter(|k| k != "usage").collect();
    assert_eq!(
        k,
        [
            "turnStarted",
            "sessionStarted",
            "other",
            "toolStarted",
            "other",
            "other",
            "toolFinished",
            "turnFinished",
            "other",
            "sessionEnded"
        ]
    );
    let sid = evs[0].session_id.clone().unwrap();
    assert!(evs.iter().all(|e| e.session_id.as_deref() == Some(sid.as_str())));
    assert!(evs
        .iter()
        .any(|e| matches!(&e.kind, AgentEvent::ToolStarted { summary, .. } if summary == "Shell: touch cursor-a.txt")));
    let usage = evs
        .iter()
        .find_map(|e| match &e.kind {
            AgentEvent::Usage { usage } => usage.context.clone(),
            _ => None,
        })
        .unwrap();
    assert_eq!(usage.used_tokens, 38532);
    let mut t = StatusTracker::new(0);
    let statuses: Vec<AgentStatus> = evs
        .iter()
        .flat_map(|e| t.apply(e))
        .filter_map(|c| match c {
            TrackerChange::Status { to, .. } => Some(to),
            _ => None,
        })
        .collect();
    // beforeSubmitPrompt arrives before sessionStart on the first turn
    assert_eq!(
        statuses,
        [AgentStatus::Running, AgentStatus::Idle, AgentStatus::Running, AgentStatus::Done, AgentStatus::Exited]
    );
}

#[test]
fn cursor_transcript_and_plugin() {
    let c = Cursor::default();
    let path = fixture("cursor/transcript-basic.jsonl");
    let page = c.read_chat(&path, None, 10).unwrap();
    assert_eq!(page.messages.len(), 3);
    assert_eq!(page.messages[0].role, ChatRole::User);
    assert_eq!(
        page.messages[0].parts,
        [ChatPart::Text { text: "What is the muster codeword? Then run the shell command: touch cursor-a.txt".into() }]
    );
    assert_eq!(c.turn_state(&path).unwrap(), TurnState::Ended);

    let dir = std::env::temp_dir().join(format!("muster-cursor-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let instr = dir.join("i.md");
    std::fs::write(&instr, "Use the muster CLI.").unwrap();
    let mut spec = LaunchSpec::new("card1", "/w");
    spec.hooks = Some(HookConfig::new("/opt/muster-hook", "/tmp/s.sock", dir.join("state")));
    spec.instructions = Some(instr);
    spec.session_id = Some("bf904a17-e6fd-46bd-a446-012784d81731".into());
    spec.prompt = Some("hi".into());
    let cmd = c.launch(&spec).unwrap();
    assert_eq!(cmd.args[0], "--plugin-dir");
    let plugin = PathBuf::from(&cmd.args[1]);
    assert_eq!(cmd.args[2..], ["--resume", "bf904a17-e6fd-46bd-a446-012784d81731", "--", "hi"]);
    let hooks: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(plugin.join("hooks/hooks.json")).unwrap()).unwrap();
    assert_eq!(hooks["version"], 1);
    assert_eq!(hooks["hooks"]["stop"][0]["command"], "/opt/muster-hook hook stop");
    assert_eq!(hooks["hooks"]["sessionStart"].as_array().unwrap().len(), 2);
    let ctx: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(plugin.join("session-context.json")).unwrap()).unwrap();
    assert_eq!(ctx["additional_context"], "Use the muster CLI.");
    assert!(plugin.join(".cursor-plugin/plugin.json").is_file());
    assert!(cmd.env.contains(&("MUSTER_AGENT_ID".into(), "cursor".into())));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn opencode_session_and_messages() {
    let s = muster_agents::opencode::parse_session(
        &std::fs::read_to_string(fixture("opencode/session-failed.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(s.id, "ses_muster_test_0001");
    assert!(!s.busy);
    assert_eq!(s.outcome.as_deref(), Some("failed"));
    assert_eq!(s.model.as_deref(), Some("big-pickle"));
    let m = muster_agents::opencode::parse_messages(
        &std::fs::read_to_string(fixture("opencode/messages-failed.json")).unwrap(),
    );
    assert_eq!(m.len(), 2);
    assert_eq!(m[0].role, ChatRole::User);
    assert_eq!(m[0].parts, [ChatPart::Text { text: "reply with the single word ok".into() }]);
    assert!(matches!(&m[1].parts[0], ChatPart::Text { text } if text.starts_with("Error: Free usage limit")));
    let o = Opencode::default();
    let mut spec = LaunchSpec::new("c", "/w");
    spec.session_id = o.new_session_id();
    spec.prompt = Some("hi".into());
    let cmd = o.launch(&spec).unwrap();
    assert_eq!(cmd.args[0], "--session");
    assert!(cmd.args[1].starts_with("ses_muster"));
    assert_eq!(cmd.args[2..], ["--prompt", "hi"]);
    assert_eq!(o.session_query("ses_x").args, ["api", "GET", "/api/session/ses_x"]);
}

#[test]
fn registry_has_all_agents() {
    let r = AdapterRegistry::default();
    for id in ["claude", "codex", "cursor", "opencode", "gemini", "antigravity", "qwen", "pi"] {
        assert!(r.get(id).is_some(), "{id}");
    }
    let g = r.get("gemini").unwrap();
    let mut spec = LaunchSpec::new("c", "/w");
    spec.session_id = g.new_session_id();
    spec.prompt = Some("hi".into());
    let cmd = g.launch(&spec).unwrap();
    assert_eq!(cmd.args[0], "--session-id");
    assert_eq!(cmd.args[2..], ["-i", "hi"]);
    assert_eq!(
        r.get("antigravity").unwrap().resume(&LaunchSpec::new("c", "/w"), "x").unwrap().args,
        ["--conversation", "x"]
    );

    let q = r.get("qwen").unwrap();
    let mut spec = LaunchSpec::new("c", "/w");
    spec.session_id = q.new_session_id();
    spec.prompt = Some("hi".into());
    let cmd = q.launch(&spec).unwrap();
    assert_eq!((cmd.program.as_str(), cmd.args[0].as_str()), ("qwen", "--session-id"));
    assert_eq!(cmd.args[2..], ["-i", "hi"]);
    assert_eq!(q.resume(&LaunchSpec::new("c", "/w"), "x").unwrap().args, ["--resume", "x"]);

    let p = r.get("pi").unwrap();
    let mut spec = LaunchSpec::new("c", "/w");
    spec.session_id = p.new_session_id();
    spec.prompt = Some("-v is broken".into());
    let cmd = p.launch(&spec).unwrap();
    assert_eq!((cmd.program.as_str(), cmd.args[0].as_str()), ("pi", "--session-id"));
    assert_eq!(cmd.args[2..], ["--", "-v is broken"]);
    assert_eq!(p.resume(&LaunchSpec::new("c", "/w"), "x").unwrap().args, ["--session-id", "x"]);
}

#[test]
fn model_flags_go_before_the_prompt() {
    let r = AdapterRegistry::default();
    let mut spec = LaunchSpec::new("c", "/w");
    spec.model = Some("model-a".into());
    spec.prompt = Some("hi".into());
    spec.extra_args = vec!["--extra".into()];
    // (agent, expected launch args, expected resume args with session "s1")
    let cases: &[(&str, &[&str], &[&str])] = &[
        (
            "claude",
            &["--model", "model-a", "--extra", "--", "hi"],
            &["--resume", "s1", "--model", "model-a", "--extra", "--", "hi"],
        ),
        ("codex", &["-m", "model-a", "--extra", "--", "hi"], &["resume", "-m", "model-a", "--extra", "s1", "hi"]),
        (
            "cursor",
            &["--model", "model-a", "--extra", "--", "hi"],
            &["--resume", "s1", "--model", "model-a", "--extra", "--", "hi"],
        ),
        (
            "antigravity",
            &["--model", "model-a", "--extra", "-i", "hi"],
            &["--conversation", "s1", "--model", "model-a", "--extra", "-i", "hi"],
        ),
        (
            "gemini",
            &["-m", "model-a", "--extra", "-i", "hi"],
            &["--resume", "s1", "-m", "model-a", "--extra", "-i", "hi"],
        ),
        (
            "qwen",
            &["-m", "model-a", "--extra", "-i", "hi"],
            &["--resume", "s1", "-m", "model-a", "--extra", "-i", "hi"],
        ),
        (
            "pi",
            &["--model", "model-a", "--extra", "--", "hi"],
            &["--session-id", "s1", "--model", "model-a", "--extra", "--", "hi"],
        ),
    ];
    for (id, launch, resume) in cases {
        let a = r.get(id).unwrap();
        assert!(a.model_flag().is_some(), "{id}");
        assert_eq!(a.launch(&spec).unwrap().args, *launch, "{id}");
        assert_eq!(a.resume(&spec, "s1").unwrap().args, *resume, "{id}");
    }
    // opencode 2's TUI has no model option.
    let o = r.get("opencode").unwrap();
    assert_eq!(o.model_flag(), None);
    let e = o.launch(&spec).unwrap_err();
    assert_eq!(e.kind(), std::io::ErrorKind::Unsupported);
    assert!(e.to_string().contains("model"), "{e}");
    // No model: nothing added, for every agent.
    spec.model = None;
    for id in ["claude", "codex", "opencode", "gemini", "qwen", "pi", "cursor", "antigravity"] {
        let args = r.get(id).unwrap().launch(&spec).unwrap().args;
        assert!(!args.iter().any(|a| a == "model-a" || a == "-m" || a == "--model"), "{id}: {args:?}");
    }
}

#[test]
fn antigravity_session_discovery_usage_and_chat() {
    let dir = std::env::temp_dir().join(format!("muster-agents-agy-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let cwd = dir.join("repo");
    std::fs::create_dir_all(&cwd).unwrap();

    let conv_id = "93bc30f8-104c-4ad1-97a4-b9a7d8f08316";
    let logs_dir = dir.join("brain").join(conv_id).join(".system_generated").join("logs");
    std::fs::create_dir_all(&logs_dir).unwrap();
    let transcript = logs_dir.join("transcript.jsonl");
    let lines = [
        r#"{"step_index":0,"source":"USER_EXPLICIT","type":"USER_INPUT","status":"DONE","created_at":"2026-12-08T07:42:53Z","content":"<USER_REQUEST>\nCheck the repo.\n</USER_REQUEST>\n<ADDITIONAL_METADATA>\nnow\n</ADDITIONAL_METADATA>"}"#,
        r#"{"step_index":1,"source":"MODEL","type":"PLANNER_RESPONSE","status":"DONE","created_at":"2026-12-08T07:42:54Z","model":"gemini-4-neon-medium","input_tokens":2100,"cache_read_tokens":9800,"output_tokens":120,"tool_calls":[{"name":"run_command","args":{"CommandLine":"\"git status\""}}]}"#,
        r#"{"step_index":2,"source":"MODEL","type":"GENERIC","status":"DONE","created_at":"2026-12-08T07:42:55Z","content":"clean"}"#,
        r#"{"step_index":3,"source":"MODEL","type":"PLANNER_RESPONSE","status":"DONE","created_at":"2026-12-08T07:42:56Z","model":"gemini-4-neon-medium","input_tokens":3500,"cache_read_tokens":12000,"output_tokens":80,"content":"Everything looks clean."}"#,
    ];
    std::fs::write(&transcript, lines.join("\n") + "\n").unwrap();

    let agy = Antigravity { program: "agy".into(), home: dir.clone() };
    let now = now_ms();

    // 1. Fallback discovery via history.jsonl
    let hist = format!(
        "{{\"display\":\"Check the repo.\",\"timestamp\":{now},\"workspace\":\"{}\",\"conversationId\":\"{conv_id}\"}}\n",
        cwd.display()
    );
    std::fs::write(dir.join("history.jsonl"), hist).unwrap();
    let found = agy.find_session(&cwd, now.saturating_sub(1000)).expect("find via history.jsonl");
    assert_eq!(found.session_id, conv_id);
    assert_eq!(found.transcript.as_deref(), Some(transcript.as_path()));
    assert!(agy.validate_transcript_path(&transcript).is_some());
    assert!(agy.validate_transcript_path(&dir.join("history.jsonl")).is_none());

    // 2. Primary discovery via conversation_summaries.db
    std::fs::remove_file(dir.join("history.jsonl")).unwrap();
    let db = rusqlite::Connection::open(dir.join("conversation_summaries.db")).unwrap();
    db.execute(
        "CREATE TABLE conversation_summaries (conversation_id text, workspace_uris text, last_modified_time datetime)",
        [],
    )
    .unwrap();
    let uris = format!("[\"file://{}\"]", cwd.display());
    db.execute("INSERT INTO conversation_summaries VALUES (?1, ?2, '2026-12-08 08:00:00+00:00')", [conv_id, &uris])
        .unwrap();
    drop(db);
    let found_db = agy.find_session(&cwd, now.saturating_sub(1000)).expect("find via db");
    assert_eq!(found_db.session_id, conv_id);

    // 3. Log events: turn start, usage (model + context), tool call, turn finish
    let (events, next) = agy.log_events("card-1", &transcript, 0).unwrap();
    assert!(next > 0);
    assert!(matches!(&events[0].kind, AgentEvent::TurnStarted { prompt: Some(p) } if p == "Check the repo."));
    let usages: Vec<&UsageSnapshot> = events
        .iter()
        .filter_map(|e| match &e.kind {
            AgentEvent::Usage { usage } => Some(usage),
            _ => None,
        })
        .collect();
    assert_eq!(usages.len(), 2);
    assert_eq!(usages[1].model_id.as_deref(), Some("gemini-4-neon-medium"));
    assert_eq!(usages[1].context.as_ref().unwrap().used_tokens, 15500);
    assert!(events.iter().any(|e| matches!(&e.kind, AgentEvent::ToolStarted { tool, .. } if tool == "run_command")));
    assert!(events.iter().any(|e| matches!(
        &e.kind,
        AgentEvent::TurnFinished { last_message: Some(m), .. } if m == "Everything looks clean."
    )));

    // 4. Context usage, raw model id, rename command & turn state
    let ctx = agy.context_usage(&transcript).unwrap().expect("context usage");
    assert_eq!(ctx.used_tokens, 15500);
    assert_eq!(agy.transcript_model_id(&transcript).unwrap().as_deref(), Some("gemini-4-neon-medium"));
    assert_eq!(
        agy.rename_prompt_command("title it", Some("gemini-4-neon-medium")).unwrap().args,
        [
            "--disable-slash-commands",
            "--print-timeout",
            "30s",
            "--model",
            "gemini-4-neon-medium",
            "--print",
            "title it"
        ]
    );
    assert_eq!(agy.turn_state(&transcript).unwrap(), TurnState::Ended);

    // 5. Chat reading
    let page = agy.read_chat(&transcript, None, 20).unwrap();
    assert_eq!(page.messages.len(), 3);
    assert_eq!(page.messages[0].role, ChatRole::User);
    assert!(matches!(&page.messages[0].parts[0], ChatPart::Text { text } if text == "Check the repo."));
    assert_eq!(page.messages[1].role, ChatRole::Assistant);
    assert_eq!(page.messages[1].model.as_deref(), Some("gemini-4-neon-medium"));
    assert!(matches!(&page.messages[1].parts[0], ChatPart::ToolCall { name, .. } if name == "run_command"));
    assert_eq!(page.messages[2].role, ChatRole::Assistant);
    assert!(matches!(&page.messages[2].parts[0], ChatPart::Text { text } if text == "Everything looks clean."));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn antigravity_ask_question_needs_you_and_resumes() {
    use std::io::Write;

    let dir = std::env::temp_dir().join(format!("muster-agents-agy-ask-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let conv_id = "00000000-0000-4000-8000-000000000001";
    let logs_dir = dir.join("brain").join(conv_id).join(".system_generated").join("logs");
    std::fs::create_dir_all(&logs_dir).unwrap();
    let transcript = logs_dir.join("transcript.jsonl");

    let step0 = r#"{"step_index":0,"source":"USER_EXPLICIT","type":"USER_INPUT","status":"DONE","content":"<USER_REQUEST>\nWrite a README.\n</USER_REQUEST>"}"#;
    let step1 = r#"{"step_index":1,"source":"MODEL","type":"PLANNER_RESPONSE","status":"DONE","model":"gemini-4-neon-medium","input_tokens":5000,"cache_read_tokens":10000,"tool_calls":[{"name":"ask_question","args":{"questions":"[{\"is_multi_select\":false,\"options\":[\"(Recommended) Quick start first\",\"Reference first\"],\"question\":\"How should the README be organized?\"},{\"is_multi_select\":true,\"options\":[\"Install\",\"Usage\"],\"question\":\"Which sections should it have?\"}]"}},{"name":"update_steps","args":{"steps":"[]"}}]}"#;
    std::fs::write(&transcript, format!("{step0}\n{step1}\n")).unwrap();

    let agy = Antigravity { program: "agy".into(), home: dir.clone() };
    let mut tracker = StatusTracker::new(0);

    // 1. ask_question transitions the card to NeedsYou (without an unclickable approval form).
    let (events, off1) = agy.log_events("card-1", &transcript, 0).unwrap();
    for ev in &events {
        tracker.apply(ev);
    }
    assert_eq!(tracker.status, AgentStatus::NeedsYou);
    let questions = events
        .iter()
        .find_map(|e| match &e.kind {
            AgentEvent::QuestionAsked { questions, .. } => Some(questions),
            _ => None,
        })
        .expect("ask_question emits QuestionAsked");
    assert_eq!(questions.len(), 2);
    assert_eq!(questions[0].question, "How should the README be organized?");
    assert!(!questions[0].multi_select);
    assert_eq!(questions[0].options.len(), 2);
    assert_eq!(questions[0].options[0].label, "(Recommended) Quick start first");
    assert_eq!(questions[1].question, "Which sections should it have?");
    assert!(questions[1].multi_select);
    // Quiet-time turn_state check must not clear NeedsYou while waiting.
    assert_eq!(agy.turn_state(&transcript).unwrap(), TurnState::InProgress);
    assert!(tracker.apply_turn_state(TurnState::InProgress, 100).is_empty());
    assert_eq!(tracker.status, AgentStatus::NeedsYou);

    // 2. Answering in the terminal appends a GENERIC step → immediately back to Running.
    let step2 = r#"{"step_index":2,"source":"MODEL","type":"GENERIC","status":"DONE","content":"A1: (Recommended) Quick start first\nA2: Install"}"#;
    writeln!(std::fs::OpenOptions::new().append(true).open(&transcript).unwrap(), "{step2}").unwrap();
    let (events2, off2) = agy.log_events("card-1", &transcript, off1).unwrap();
    assert!(events2.iter().any(|e| matches!(&e.kind, AgentEvent::ToolFinished { ok: true, .. })));
    for ev in &events2 {
        tracker.apply(ev);
    }
    assert_eq!(tracker.status, AgentStatus::Running);

    // 3. Final PLANNER_RESPONSE finishes the turn → Done.
    let step3 = r#"{"step_index":3,"source":"MODEL","type":"PLANNER_RESPONSE","status":"DONE","model":"gemini-4-neon-medium","content":"README written."}"#;
    writeln!(std::fs::OpenOptions::new().append(true).open(&transcript).unwrap(), "{step3}").unwrap();
    let (events3, _) = agy.log_events("card-1", &transcript, off2).unwrap();
    for ev in &events3 {
        tracker.apply(ev);
    }
    assert_eq!(tracker.status, AgentStatus::Done);

    // 4. Escape on a question cancels its step: the card must not stay in NeedsYou.
    std::fs::write(&transcript, format!("{step0}\n{step1}\n")).unwrap();
    let (events, off) = agy.log_events("card-1", &transcript, 0).unwrap();
    for ev in &events {
        tracker.apply(ev);
    }
    assert_eq!(tracker.status, AgentStatus::NeedsYou);
    let canceled =
        r#"{"step_index":2,"source":"MODEL","type":"GENERIC","status":"CANCELED","content":"Step was canceled"}"#;
    writeln!(std::fs::OpenOptions::new().append(true).open(&transcript).unwrap(), "{canceled}").unwrap();
    let (events, _) = agy.log_events("card-1", &transcript, off).unwrap();
    for ev in &events {
        tracker.apply(ev);
    }
    assert_eq!(agy.turn_state(&transcript).unwrap(), TurnState::Interrupted);
    tracker.apply_turn_state(TurnState::Interrupted, 200);
    assert_eq!(tracker.status, AgentStatus::Idle);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn antigravity_executor_error_in_db_ends_turn() {
    use std::io::Write;

    let dir = std::env::temp_dir().join(format!("muster-agents-agy-err-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let conv_id = "00000000-0000-4000-8000-000000000002";
    let logs_dir = dir.join("brain").join(conv_id).join(".system_generated").join("logs");
    let convs_dir = dir.join("conversations");
    std::fs::create_dir_all(&logs_dir).unwrap();
    std::fs::create_dir_all(&convs_dir).unwrap();
    let transcript = logs_dir.join("transcript.jsonl");
    let db_path = convs_dir.join(format!("{conv_id}.db"));

    // Tool finished at step 2; then the next model call failed with HTTP 404 (step 3 in SQLite,
    // omitted from transcript.jsonl).
    let lines = [
        r#"{"step_index":0,"source":"USER_EXPLICIT","type":"USER_INPUT","status":"DONE","content":"<USER_REQUEST>\nFix it.\n</USER_REQUEST>"}"#,
        r#"{"step_index":1,"source":"MODEL","type":"PLANNER_RESPONSE","status":"DONE","model":"gemini-4-neon-medium","tool_calls":[{"name":"run_command","args":{"CommandLine":"git status"}}]}"#,
        r#"{"step_index":2,"source":"MODEL","type":"GENERIC","status":"DONE","content":"clean"}"#,
    ];
    std::fs::write(&transcript, lines.join("\n") + "\n").unwrap();

    let conn = rusqlite::Connection::open(&db_path).unwrap();
    conn.execute_batch(
        "CREATE TABLE steps (idx integer PRIMARY KEY, step_type integer NOT NULL, status integer NOT NULL);
         INSERT INTO steps (idx, step_type, status) VALUES (0, 14, 3), (1, 15, 3), (2, 132, 3);",
    )
    .unwrap();

    let agy = Antigravity { program: "agy".into(), home: dir.clone() };
    let mut tracker = StatusTracker::new(0);
    let (events, _) = agy.log_events("card-err", &transcript, 0).unwrap();
    for ev in &events {
        tracker.apply(ev);
    }
    assert_eq!(tracker.status, AgentStatus::Running);
    // Still running before the error step is written.
    assert_eq!(agy.turn_state(&transcript).unwrap(), TurnState::InProgress);

    // Executor writes step_type=17 (ERROR_MESSAGE) at idx 3 without touching transcript.jsonl.
    conn.execute("INSERT INTO steps (idx, step_type, status) VALUES (3, 17, 3)", []).unwrap();
    assert_eq!(agy.turn_state(&transcript).unwrap(), TurnState::Ended);
    tracker.apply_turn_state(TurnState::Ended, 100);
    assert_eq!(tracker.status, AgentStatus::Done);

    // If a new USER_INPUT is written to transcript.jsonl at step 4 before SQLite flushes step 4,
    // the stale error at idx 3 must not end the new turn.
    writeln!(
        std::fs::OpenOptions::new().append(true).open(&transcript).unwrap(),
        r#"{{"step_index":4,"source":"USER_EXPLICIT","type":"USER_INPUT","status":"DONE","content":"<USER_REQUEST>\ncontinue\n</USER_REQUEST>"}}"#
    )
    .unwrap();
    assert_eq!(agy.turn_state(&transcript).unwrap(), TurnState::InProgress);

    drop(conn);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn pi_session_log_model_usage_and_chat() {
    let dir = std::env::temp_dir().join(format!("muster-agents-pi-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let cwd = dir.join("repo");
    std::fs::create_dir_all(&cwd).unwrap();

    let sid = "45f962c4-92f0-4839-80a5-bc65563b837f";
    let slug_dir = dir.join("sessions").join(muster_agents::pi::cwd_slug(&cwd));
    std::fs::create_dir_all(&slug_dir).unwrap();
    let log = slug_dir.join(format!("2026-12-07T16-55-23-603Z_{sid}.jsonl"));
    let lines = [
        format!(r#"{{"type":"session","version":3,"id":"{sid}","timestamp":"2026-12-07T16:55:23.603Z","cwd":"{}"}}"#, cwd.display()),
        r#"{"type":"model_change","id":"m1","parentId":null,"timestamp":"2026-12-07T16:55:25.005Z","provider":"claude-bridge","modelId":"claude-fable-5-2"}"#.into(),
        r#"{"type":"message","id":"u1","timestamp":"2026-12-07T16:56:28.256Z","message":{"role":"user","content":[{"type":"text","text":"Check git status"}]}}"#.into(),
        r#"{"type":"message","id":"a1","timestamp":"2026-12-07T16:56:32.023Z","message":{"role":"assistant","model":"claude-fable-5-2","stopReason":"toolUse","usage":{"input":2,"output":200,"cacheRead":52716,"cacheWrite":6193},"content":[{"type":"thinking","thinking":"..."},{"type":"toolCall","id":"toolu_1","name":"bash","arguments":{"command":"git status"}}]}}"#.into(),
        r#"{"type":"message","id":"t1","timestamp":"2026-12-07T16:56:32.096Z","message":{"role":"toolResult","toolCallId":"toolu_1","toolName":"bash","content":[{"type":"text","text":"clean"}]}}"#.into(),
        r#"{"type":"message","id":"a2","timestamp":"2026-12-07T16:56:35.000Z","message":{"role":"assistant","model":"claude-fable-5-2","stopReason":"stop","usage":{"input":2,"output":150,"cacheRead":83632,"cacheWrite":1976},"content":[{"type":"text","text":"Working tree is clean."}]}}"#.into(),
    ];
    std::fs::write(&log, lines.join("\n") + "\n").unwrap();
    std::fs::write(
        dir.join("models-store.json"),
        r#"{"anthropic":{"models":[{"id":"claude-fable-5-2","contextWindow":1000000}]}}"#,
    )
    .unwrap();

    let pi = Pi { program: "pi".into(), sessions_dir: dir.join("sessions") };
    assert_eq!(pi.transcript_path(sid, &cwd).as_deref(), Some(log.as_path()));
    assert!(pi.validate_transcript_path(&log).is_some());

    let (events, next) = pi.log_events("card-1", &log, 0).unwrap();
    assert!(next > 0);
    assert!(events
        .iter()
        .any(|e| matches!(&e.kind, AgentEvent::TurnStarted { prompt: Some(p) } if p == "Check git status")));
    assert!(events.iter().any(|e| matches!(&e.kind, AgentEvent::ToolStarted { tool, .. } if tool == "bash")));
    assert!(events.iter().any(|e| matches!(&e.kind, AgentEvent::ToolFinished { tool, .. } if tool == "bash")));
    assert!(events.iter().any(|e| matches!(
        &e.kind,
        AgentEvent::TurnFinished { last_message: Some(m), .. } if m == "Working tree is clean."
    )));

    let ctx = pi.context_usage(&log).unwrap().expect("context usage");
    assert_eq!(ctx.used_tokens, 2 + 83632 + 1976);
    assert_eq!(ctx.window_tokens, Some(1_000_000));
    assert!((ctx.used_percent.unwrap() - 8.561).abs() < 0.01);
    assert_eq!(pi.transcript_model_id(&log).unwrap().as_deref(), Some("claude-fable-5-2"));
    assert_eq!(
        pi.rename_prompt_command("title it", Some("claude-fable-5-2")).unwrap().args,
        ["-p", "--no-session", "--no-tools", "--model", "claude-fable-5-2", "--", "title it"]
    );
    assert_eq!(pi.turn_state(&log).unwrap(), TurnState::Ended);

    let page = pi.read_chat(&log, None, 20).unwrap();
    assert_eq!(page.messages.len(), 3);
    assert_eq!(page.messages[0].role, ChatRole::User);
    assert_eq!(page.messages[1].model.as_deref(), Some("claude-fable-5-2"));
    assert!(matches!(&page.messages[1].parts[0], ChatPart::Thinking));
    assert!(matches!(&page.messages[1].parts[1], ChatPart::ToolCall { name, .. } if name == "bash"));
    assert!(matches!(&page.messages[2].parts[0], ChatPart::Text { text } if text == "Working tree is clean."));

    let _ = std::fs::remove_dir_all(&dir);
}

fn agy_hooks(dir: &std::path::Path) -> HookConfig {
    HookConfig::new("/opt/muster app/muster-hook", dir.join("hook.sock"), dir.join("state"))
}

/// The `statusLine` of the settings file in `args`.
fn agy_statusline(args: &[String]) -> serde_json::Value {
    let i = args.iter().position(|a| a == "--settings").expect("--settings");
    let text = std::fs::read_to_string(&args[i + 1]).unwrap();
    serde_json::from_str::<serde_json::Value>(&text).unwrap()["statusLine"].clone()
}

#[test]
fn antigravity_status_line_is_added_per_launch() {
    let dir = std::env::temp_dir().join(format!("muster-agents-agy-sl-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let agy = Antigravity { program: "agy".into(), home: dir.clone() };
    let mut spec = LaunchSpec::new("card-1", "/w");
    spec.hooks = Some(agy_hooks(&dir));
    spec.hook_secret = Some("s3cret".into());
    spec.prompt = Some("hi".into());

    // Versions that are too old or unknown would refuse to start with the option.
    for v in [None, Some("1.5.7"), Some("agy: not a version")] {
        spec.cli_version = v.map(str::to_string);
        let cmd = agy.launch(&spec).unwrap();
        assert_eq!(cmd.args, ["-i", "hi"], "{v:?}");
        assert!(cmd.env.is_empty());
    }

    spec.cli_version = Some("1.5.8\n".into());
    let cmd = agy.resume(&spec, "conv").unwrap();
    assert_eq!(
        (&cmd.args[..2], &cmd.args[4..]),
        (&["--conversation".into(), "conv".into()][..], &["-i".into(), "hi".into()][..])
    );
    let sl = agy_statusline(&cmd.args);
    assert_eq!(sl["command"], "'/opt/muster app/muster-hook' statusline");
    // The built-in line stays on screen.
    assert_eq!(sl["stack_with_default"], true);
    let env = |cmd: &CommandSpec, k: &str| cmd.env.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone());
    assert_eq!(env(&cmd, "MUSTER_AGENT_ID").as_deref(), Some("antigravity"));
    assert_eq!(env(&cmd, "MUSTER_HOOK_SECRET").as_deref(), Some("s3cret"));
    assert_eq!(env(&cmd, "MUSTER_STATUSLINE_CHAIN"), None);

    // The user's own command is chained, and a line they turned off stays off.
    let settings = dir.join("settings.json");
    std::fs::write(&settings, r#"{"statusLine":{"type":"command","command":"my-line --short"}}"#).unwrap();
    let cmd = agy.launch(&spec).unwrap();
    assert_eq!(env(&cmd, "MUSTER_STATUSLINE_CHAIN").as_deref(), Some("my-line --short"));
    assert_eq!(agy_statusline(&cmd.args)["stack_with_default"], false);
    std::fs::write(&settings, r#"{"statusLine":{"type":"","command":"my-line","enabled":false}}"#).unwrap();
    let cmd = agy.launch(&spec).unwrap();
    assert_eq!(env(&cmd, "MUSTER_STATUSLINE_CHAIN"), None);
    assert_eq!(agy_statusline(&cmd.args)["stack_with_default"], false);

    // The user's own --settings wins.
    spec.extra_args = vec!["--settings".into(), "{}".into()];
    assert_eq!(agy.launch(&spec).unwrap().args, ["--settings", "{}", "-i", "hi"]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn antigravity_quota_comes_from_the_status_line() {
    let agy = Antigravity::default();
    let env = |kind: &str, payload: &str| -> HookEnvelope {
        serde_json::from_str(&format!(
            r#"{{"v":1,"kind":"{kind}","event":"StatusLine","cardId":"c1","agentId":"antigravity","wantsReply":false,"payload":{payload}}}"#
        ))
        .unwrap()
    };
    let payload = r#"{"session_id":"","transcript_path":"/x","model":{"id":"m"},"quota":{
        "3p-5h":{"remaining_fraction":1},
        "3p-weekly":{"remaining_fraction":0.5,"reset_time":"2026-11-20T00:00:00Z","reset_in_seconds":9},
        "gemini-5h":{"remaining_fraction":0.75,"reset_time":"2026-11-14T08:17:43Z","reset_in_seconds":9},
        "gemini-weekly":{"remaining_fraction":0}}}"#
        .replace('\n', " ");
    let events = agy.normalize(&env("statusline", &payload), 7);
    assert_eq!(events.len(), 1);
    // Nothing but the quota is taken from it.
    assert_eq!((&events[0].session_id, &events[0].transcript_path), (&None, &None));
    let AgentEvent::Usage { usage } = &events[0].kind else { panic!("{events:?}") };
    assert_eq!((&usage.context, &usage.model_id), (&None, &None));
    let w: Vec<_> = usage
        .rate_limits
        .as_ref()
        .unwrap()
        .windows
        .iter()
        .map(|w| (w.name.as_str(), w.window_minutes, w.used_percent, w.resets_at_ms))
        .collect();
    assert_eq!(
        w,
        [
            ("gemini-5h", Some(300), 25.0, Some(1_794_644_263_000)),
            ("gemini-weekly", Some(10080), 100.0, None),
            ("3p-5h", Some(300), 0.0, None),
            ("3p-weekly", Some(10080), 50.0, Some(1_795_132_800_000)),
        ]
    );
    // An API key has no quota, and other envelopes are not for this.
    for (kind, p) in [("statusline", r#"{"quota":{}}"#), ("statusline", "null"), ("hook", payload.as_str())] {
        assert!(agy.normalize(&env(kind, p), 7).is_empty(), "{kind} {p}");
    }
}
