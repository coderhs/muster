//! Antigravity CLI (`agy`) adapter.
//!
//! Status, model, context usage and chat come from Antigravity's own transcript log
//! (`~/.gemini/antigravity-cli/brain/<conversation_id>/.system_generated/logs/transcript.jsonl`),
//! and session discovery matches the card's working directory and launch time against
//! `conversation_summaries.db` (read-only) with a fallback to `history.jsonl`.
//! Muster never edits Antigravity's own config or databases.

use std::io;
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::adapter::*;
use crate::chat::{self, Line};
use crate::claude::one_line;
use crate::tail::{contains, lines_after, ReverseLines};
use crate::types::*;

#[derive(Debug, Clone)]
pub struct Antigravity {
    pub program: String,
    /// `~/.gemini/antigravity-cli`. Only read.
    pub home: PathBuf,
}

impl Default for Antigravity {
    fn default() -> Self {
        let home = home_dir()
            .map(|h| h.join(".gemini").join("antigravity-cli"))
            .unwrap_or_else(|| PathBuf::from(".gemini/antigravity-cli"));
        Antigravity { program: "agy".into(), home }
    }
}

/// Antigravity's internal step type for executor/API errors (e.g. HTTP 404 NOT_FOUND),
/// written to `conversations/<id>.db` (`steps` table) but omitted from `transcript.jsonl`.
const STEP_TYPE_ERROR_MESSAGE: i64 = 17;

impl Antigravity {
    pub fn brain_dir(&self) -> PathBuf {
        self.home.join("brain")
    }

    fn transcript_for(&self, session_id: &str) -> Option<PathBuf> {
        if session_id.is_empty() || session_id.contains('/') || session_id.contains('\\') || session_id.contains("..") {
            return None;
        }
        let p = self.brain_dir().join(session_id).join(".system_generated").join("logs").join("transcript.jsonl");
        p.is_file().then_some(p)
    }

    /// Latest `(idx, step_type)` from `conversations/<id>.db` (read-only), if present.
    fn latest_db_step(&self, session_id: &str) -> Option<(i64, i64)> {
        if session_id.is_empty() || session_id.contains('/') || session_id.contains('\\') || session_id.contains("..") {
            return None;
        }
        let db_path = self.home.join("conversations").join(format!("{session_id}.db"));
        if !db_path.is_file() {
            return None;
        }
        let flags = rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX;
        let conn = rusqlite::Connection::open_with_flags(&db_path, flags).ok()?;
        let _ = conn.busy_timeout(std::time::Duration::from_millis(50));
        conn.query_row("SELECT idx, step_type FROM steps ORDER BY idx DESC LIMIT 1", [], |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?))
        })
        .ok()
    }

    /// True when `conversations/<id>.db` has a newer `ERROR_MESSAGE` step that is absent
    /// from `transcript.jsonl` (meaning the executor aborted the turn with an API error).
    fn ended_in_db_error(&self, transcript: &Path, transcript_last_idx: Option<i64>) -> bool {
        let Some(sid) = conversation_id_from_path(transcript) else { return false };
        let Some((db_idx, step_type)) = self.latest_db_step(&sid) else { return false };
        step_type == STEP_TYPE_ERROR_MESSAGE && transcript_last_idx.is_none_or(|i| db_idx > i)
    }

    fn cmd(&self, spec: &LaunchSpec, mut args: Vec<String>) -> io::Result<CommandSpec> {
        args.extend(spec.launch_args(self.model_flag())?);
        if let Some(p) = spec.prompt.as_ref().filter(|p| !p.trim().is_empty()) {
            args.extend(["-i".into(), p.clone()]);
        }
        Ok(CommandSpec {
            program: spec.program.clone().unwrap_or_else(|| self.program.clone()),
            args,
            env: Vec::new(),
            cwd: spec.cwd.clone(),
        })
    }

    /// Look up candidate conversation ids for `cwd` in `conversation_summaries.db` (read-only).
    fn find_in_db(&self, cwd: &Path, started_after_ms: u64) -> Option<SessionRef> {
        let db_path = self.home.join("conversation_summaries.db");
        if !db_path.is_file() {
            return None;
        }
        let flags = rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX;
        let conn = rusqlite::Connection::open_with_flags(&db_path, flags).ok()?;
        let _ = conn.busy_timeout(std::time::Duration::from_millis(50));
        let mut stmt = conn
            .prepare(
                "SELECT conversation_id, workspace_uris FROM conversation_summaries \
                 ORDER BY last_modified_time DESC LIMIT 30",
            )
            .ok()?;
        let rows = stmt.query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))).ok()?;

        let mut best: Option<(u64, PathBuf, String)> = None;
        for row in rows.flatten() {
            let (id, uris) = row;
            if !workspace_uris_match(&uris, cwd) {
                continue;
            }
            let Some(p) = self.transcript_for(&id) else { continue };
            let created = file_timestamp_ms(&p);
            if created + 2000 < started_after_ms {
                continue;
            }
            if best.as_ref().is_none_or(|b| created < b.0) {
                best = Some((created, p, id));
            }
        }
        best.map(|(_, p, id)| SessionRef { session_id: id, transcript: Some(p) })
    }

    /// Fallback session discovery from `history.jsonl` (when the SQLite summary DB is absent).
    fn find_in_history(&self, cwd: &Path, started_after_ms: u64) -> Option<SessionRef> {
        let hist = self.home.join("history.jsonl");
        let mut r = ReverseLines::open(&hist, None).ok()?;
        let mut best: Option<(u64, PathBuf, String)> = None;
        while let Some((_, line)) = r.next_line().ok()? {
            if r.bytes_read > 1024 * 1024 {
                break;
            }
            let Ok(v) = serde_json::from_slice::<Value>(&line) else { continue };
            let Some(ws) = v.get("workspace").and_then(Value::as_str) else { continue };
            if !paths_match(Path::new(ws), cwd) {
                continue;
            }
            let ts = v.get("timestamp").and_then(Value::as_u64).unwrap_or(0);
            if ts + 2000 < started_after_ms {
                // history.jsonl is append-only; older entries won't match either.
                break;
            }
            let Some(id) = v.get("conversationId").and_then(Value::as_str) else { continue };
            let Some(p) = self.transcript_for(id) else { continue };
            let created = file_timestamp_ms(&p);
            if created + 2000 < started_after_ms {
                continue;
            }
            if best.as_ref().is_none_or(|b| created < b.0) {
                best = Some((created, p, id.to_string()));
            }
        }
        best.map(|(_, p, id)| SessionRef { session_id: id, transcript: Some(p) })
    }
}

fn file_timestamp_ms(p: &Path) -> u64 {
    std::fs::metadata(p)
        .and_then(|m| m.created().or_else(|_| m.modified()))
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn paths_match(a: &Path, b: &Path) -> bool {
    if a == b {
        return true;
    }
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(ca), Ok(cb)) => ca == cb,
        _ => false,
    }
}

fn workspace_uris_match(uris_json: &str, cwd: &Path) -> bool {
    let Ok(Value::Array(items)) = serde_json::from_str::<Value>(uris_json) else {
        return false;
    };
    items.iter().filter_map(Value::as_str).any(|uri| {
        let path_str = uri.strip_prefix("file://").unwrap_or(uri);
        // `file:///d%3A/x` or `file:///D:/x`.
        #[cfg(windows)]
        let path_str = &path_str.trim_start_matches("/").replace("%3A", ":").replace("%3a", ":").replace("%20", " ");
        paths_match(Path::new(path_str), cwd)
    })
}

/// Extract `<conversation_id>` from `.../brain/<id>/.system_generated/logs/transcript.jsonl`.
pub fn conversation_id_from_path(p: &Path) -> Option<String> {
    let logs = p.parent()?;
    let sys = logs.parent()?;
    let conv = sys.parent()?;
    conv.file_name()?.to_str().map(str::to_string)
}

impl AgentAdapter for Antigravity {
    fn id(&self) -> &'static str {
        "antigravity"
    }

    fn label(&self) -> &'static str {
        "Antigravity"
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            hooks: false,
            preset_session_id: false,
            resume: true,
            answer_permissions: false,
            transcript: true,
            context_usage: true,
            rate_limits: false,
            status_source: StatusSource::SessionLog,
        }
    }

    fn installed(&self) -> bool {
        find_on_path(&self.program).is_some()
    }

    /// `agy --model <model>` (from `--help`).
    fn model_flag(&self) -> Option<&'static str> {
        Some("--model")
    }

    fn launch(&self, spec: &LaunchSpec) -> io::Result<CommandSpec> {
        self.cmd(spec, Vec::new())
    }

    fn resume(&self, spec: &LaunchSpec, session_id: &str) -> io::Result<CommandSpec> {
        self.cmd(spec, vec!["--conversation".into(), session_id.into()])
    }

    fn find_session(&self, cwd: &Path, started_after_ms: u64) -> Option<SessionRef> {
        self.find_in_db(cwd, started_after_ms).or_else(|| self.find_in_history(cwd, started_after_ms))
    }

    fn transcript_root(&self) -> Option<PathBuf> {
        Some(self.brain_dir())
    }

    fn transcript_path(&self, session_id: &str, _cwd: &Path) -> Option<PathBuf> {
        self.transcript_for(session_id)
    }

    fn rename_prompt_command(&self, prompt: &str, model: Option<&str>) -> Option<CommandSpec> {
        let mut args = vec!["--disable-slash-commands".into(), "--print-timeout".into(), "30s".into()];
        if let Some(m) = model.map(str::trim).filter(|m| !m.is_empty()) {
            args.extend(["--model".into(), m.to_string()]);
        }
        args.extend(["--print".into(), prompt.to_string()]);
        Some(CommandSpec { program: self.program.clone(), args, env: Vec::new(), cwd: std::env::temp_dir() })
    }

    fn transcript_model_id(&self, transcript: &Path) -> io::Result<Option<String>> {
        let mut r = ReverseLines::open(transcript, None)?;
        while let Some((_, line)) = r.next_line()? {
            if r.bytes_read > chat::SCAN_BUDGET {
                break;
            }
            if contains(&line, b"\"PLANNER_RESPONSE\"") {
                let Ok(v) = serde_json::from_slice::<Value>(&line) else { continue };
                if let Some(m) = v.get("model").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()) {
                    return Ok(Some(m.to_string()));
                }
            }
        }
        Ok(None)
    }

    fn read_chat(&self, transcript: &Path, before: Option<u64>, max_messages: usize) -> io::Result<ChatPage> {
        chat::read_page(transcript, before, max_messages, &parse_chat_line)
    }

    fn read_chat_since(&self, transcript: &Path, after: u64, max_messages: usize) -> io::Result<ChatPage> {
        chat::read_since(transcript, after, max_messages, &parse_chat_line)
    }

    fn context_usage(&self, transcript: &Path) -> io::Result<Option<ContextUsage>> {
        let mut r = ReverseLines::open(transcript, None)?;
        while let Some((_, line)) = r.next_line()? {
            if r.bytes_read > chat::SCAN_BUDGET {
                break;
            }
            if contains(&line, b"\"PLANNER_RESPONSE\"") {
                let Ok(v) = serde_json::from_slice::<Value>(&line) else { continue };
                if let Some(u) = usage_from_step(&v).and_then(|u| u.context) {
                    return Ok(Some(u));
                }
            }
        }
        Ok(None)
    }

    fn turn_state(&self, transcript: &Path) -> io::Result<TurnState> {
        let mut r = ReverseLines::open(transcript, None)?;
        let mut last_idx: Option<i64> = None;
        while let Some((_, line)) = r.next_line()? {
            if r.bytes_read > chat::SCAN_BUDGET {
                break;
            }
            let Ok(v) = serde_json::from_slice::<Value>(&line) else { continue };
            if last_idx.is_none() {
                last_idx = v.get("step_index").and_then(Value::as_i64);
            }
            // Escape during a tool or question: the step is canceled and nothing follows it.
            if v.get("status").and_then(Value::as_str) == Some("CANCELED") {
                return Ok(TurnState::Interrupted);
            }
            match v.get("type").and_then(Value::as_str) {
                Some("PLANNER_RESPONSE") => {
                    let has_tools = v.get("tool_calls").and_then(Value::as_array).is_some_and(|a| !a.is_empty());
                    let done = v.get("status").and_then(Value::as_str) == Some("DONE");
                    if !has_tools && done {
                        return Ok(TurnState::Ended);
                    }
                    return Ok(if self.ended_in_db_error(transcript, last_idx) {
                        TurnState::Ended
                    } else {
                        TurnState::InProgress
                    });
                }
                Some("USER_INPUT") => {
                    return Ok(if self.ended_in_db_error(transcript, last_idx) {
                        TurnState::Ended
                    } else {
                        TurnState::InProgress
                    });
                }
                _ => {}
            }
        }
        Ok(TurnState::Unknown)
    }

    fn log_events(&self, card_id: &str, log: &Path, after: u64) -> io::Result<(Vec<NormalizedEvent>, u64)> {
        let (lines, next) = lines_after(log, after, chat::SCAN_BUDGET)?;
        let sid = conversation_id_from_path(log);
        let mut out = Vec::new();
        let now = now_ms();
        for (_, line) in lines {
            let Ok(v) = serde_json::from_slice::<Value>(&line) else { continue };
            for kind in log_events_for_step(&v) {
                out.push(NormalizedEvent {
                    card_id: card_id.to_string(),
                    agent_id: "antigravity".into(),
                    session_id: sid.clone(),
                    transcript_path: Some(log.to_string_lossy().into_owned()),
                    cwd: None,
                    subagent_id: None,
                    at_ms: now,
                    kind,
                });
            }
        }
        Ok((out, next))
    }
}

fn usage_from_step(v: &Value) -> Option<UsageSnapshot> {
    let model_id = v.get("model").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
    let input = v.get("input_tokens").and_then(Value::as_u64).unwrap_or(0);
    let cache = v.get("cache_read_tokens").and_then(Value::as_u64).unwrap_or(0);
    let used = input.saturating_add(cache);
    let context = (used > 0).then_some(ContextUsage {
        used_tokens: used,
        window_tokens: None,
        used_percent: None,
        source: UsageSource::Transcript,
    });
    if model_id.is_none() && context.is_none() {
        return None;
    }
    Some(UsageSnapshot {
        context,
        rate_limits: None,
        model_id,
        model_name: None,
        session_name: None,
        cost_usd: None,
        agent_version: None,
    })
}

/// Strip Antigravity's `<USER_REQUEST>...</USER_REQUEST>` and `<ADDITIONAL_METADATA>` tags.
pub fn clean_user_content(raw: &str) -> String {
    if let Some(start) = raw.find("<USER_REQUEST>") {
        let rest = &raw[start + "<USER_REQUEST>".len()..];
        let body = rest.find("</USER_REQUEST>").map_or(rest, |end| &rest[..end]);
        return body.trim().to_string();
    }
    raw.trim().to_string()
}

/// One `transcript.jsonl` step → zero or more status/usage events.
pub fn log_events_for_step(v: &Value) -> Vec<AgentEvent> {
    let Some(t) = v.get("type").and_then(Value::as_str) else { return Vec::new() };
    let mut out = Vec::new();
    match t {
        "USER_INPUT" => {
            let prompt = v.get("content").and_then(Value::as_str).map(clean_user_content).filter(|s| !s.is_empty());
            out.push(AgentEvent::TurnStarted { prompt });
        }
        "PLANNER_RESPONSE" => {
            if let Some(usage) = usage_from_step(v) {
                out.push(AgentEvent::Usage { usage });
            }
            let tools = v.get("tool_calls").and_then(Value::as_array);
            if let Some(calls) = tools.filter(|a| !a.is_empty()) {
                let mut questions_out = Vec::new();
                for call in calls {
                    let name = call.get("name").and_then(Value::as_str).unwrap_or("tool").to_string();
                    if name == "ask_question" {
                        let questions = parse_ask_questions(call.get("args"));
                        questions_out.push(AgentEvent::QuestionAsked { tool_use_id: None, questions });
                    } else {
                        let summary = tool_summary(&name, call.get("args"));
                        out.push(AgentEvent::ToolStarted { tool: name, summary, tool_use_id: None });
                    }
                }
                // Emit ask_question after any sibling tool calls so NeedsYou is the final state.
                out.extend(questions_out);
            } else if v.get("status").and_then(Value::as_str) == Some("DONE") {
                let last_message = v
                    .get("content")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string);
                out.push(AgentEvent::TurnFinished { last_message, error: None, background_tasks: 0 });
            }
        }
        "GENERIC" => {
            let status = v.get("status").and_then(Value::as_str);
            if matches!(status, Some("DONE" | "ERROR" | "CANCELED")) {
                out.push(AgentEvent::ToolFinished {
                    tool: "tool".into(),
                    tool_use_id: None,
                    ok: status == Some("DONE"),
                    interrupted: status == Some("CANCELED"),
                });
            }
        }
        _ => {}
    }
    out
}

/// Parse Antigravity's `ask_question` tool args (`args.questions` may be a JSON-encoded
/// string or a JSON array of `{question, options, is_multi_select}`).
fn parse_ask_questions(args: Option<&Value>) -> Vec<Question> {
    let Some(raw) = args.and_then(|a| a.get("questions")) else {
        return Vec::new();
    };
    let parsed;
    let items = match raw {
        Value::Array(arr) => arr,
        Value::String(s) => {
            let Ok(v) = serde_json::from_str::<Value>(s) else { return Vec::new() };
            parsed = v;
            let Some(arr) = parsed.as_array() else { return Vec::new() };
            arr
        }
        _ => return Vec::new(),
    };
    items
        .iter()
        .filter_map(|item| {
            let question = item.get("question").and_then(Value::as_str)?.trim();
            if question.is_empty() {
                return None;
            }
            let header =
                item.get("header").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
            let multi_select = item
                .get("is_multi_select")
                .or_else(|| item.get("multiSelect"))
                .or_else(|| item.get("multi_select"))
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let options = item
                .get("options")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|opt| match opt {
                    Value::String(s) => {
                        let label = s.trim();
                        (!label.is_empty()).then(|| QuestionOption { label: label.to_string(), description: None })
                    }
                    Value::Object(o) => {
                        let label = o.get("label").and_then(Value::as_str)?.trim();
                        if label.is_empty() {
                            return None;
                        }
                        let description = o
                            .get("description")
                            .and_then(Value::as_str)
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(str::to_string);
                        Some(QuestionOption { label: label.to_string(), description })
                    }
                    _ => None,
                })
                .collect();
            Some(Question { question: question.to_string(), header, options, multi_select })
        })
        .collect()
}

fn tool_summary(name: &str, args: Option<&Value>) -> String {
    if name == "ask_question" {
        if let Some(q) = parse_ask_questions(args).first() {
            return format!("{name}: {}", one_line(&q.question, 100));
        }
    }
    let Some(obj) = args.and_then(Value::as_object) else { return name.to_string() };
    let pick = |k: &str| obj.get(k).and_then(Value::as_str).map(unquote_arg).filter(|s| !s.is_empty());
    let detail = pick("CommandLine")
        .or_else(|| pick("toolSummary"))
        .or_else(|| pick("Path"))
        .or_else(|| pick("query"))
        .or_else(|| pick("Prompt"));
    match detail {
        Some(d) => format!("{name}: {}", one_line(&d, 100)),
        None => name.to_string(),
    }
}

/// Antigravity sometimes stores JSON-encoded string values inside `tool_calls[].args`.
fn unquote_arg(s: &str) -> String {
    serde_json::from_str::<String>(s).unwrap_or_else(|_| s.to_string())
}

fn parse_chat_line(line: &[u8], off: u64) -> Option<Line> {
    if !contains(line, b"\"USER_INPUT\"") && !contains(line, b"\"PLANNER_RESPONSE\"") {
        return None;
    }
    let v: Value = serde_json::from_slice(line).ok()?;
    let t = v.get("type")?.as_str()?;
    let ts = v.get("created_at").and_then(Value::as_str).map(str::to_string);
    let key = v
        .get("step_index")
        .and_then(Value::as_u64)
        .map(|i| format!("step-{i}"))
        .unwrap_or_else(|| format!("off-{off}"));
    match t {
        "USER_INPUT" => {
            let text = clean_user_content(v.get("content")?.as_str()?);
            if text.is_empty() {
                return None;
            }
            Some(Line { key, role: ChatRole::User, timestamp: ts, model: None, parts: vec![ChatPart::Text { text }] })
        }
        "PLANNER_RESPONSE" => {
            let mut parts = Vec::new();
            if let Some(text) = v.get("content").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()) {
                parts.push(ChatPart::Text { text: text.to_string() });
            }
            if let Some(calls) = v.get("tool_calls").and_then(Value::as_array) {
                for (i, call) in calls.iter().enumerate() {
                    let name = call.get("name").and_then(Value::as_str).unwrap_or("tool").to_string();
                    let summary = tool_summary(&name, call.get("args"));
                    let id = call
                        .get("id")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                        .unwrap_or_else(|| format!("{key}-tool-{i}"));
                    parts.push(ChatPart::ToolCall { id, name, summary });
                }
            }
            if parts.is_empty() {
                return None;
            }
            let model = v.get("model").and_then(Value::as_str).map(str::to_string);
            Some(Line { key, role: ChatRole::Assistant, timestamp: ts, model, parts })
        }
        _ => None,
    }
}
