//! Pi coding agent (`pi`) adapter.
//!
//! Pi accepts `--session-id <uuid>` to create or resume a session, and writes a JSONL log
//! under `$PI_CODING_AGENT_SESSION_DIR` or `~/.pi/agent/sessions/--<cwd-slug>--/<ts>_<id>.jsonl`.
//! The log carries `model_change` events, per-response token `usage`, `stopReason`
//! (`toolUse` / `stop`), and full user/assistant/tool messages.

use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::SystemTime;

use serde_json::Value;

use crate::adapter::*;
use crate::chat::{self, Line};
use crate::claude::one_line;
use crate::tail::{contains, lines_after, ReverseLines};
use crate::types::*;

#[derive(Debug, Clone)]
pub struct Pi {
    pub program: String,
    /// `$PI_CODING_AGENT_SESSION_DIR` or `~/.pi/agent/sessions`. Only read.
    pub sessions_dir: PathBuf,
}

impl Default for Pi {
    fn default() -> Self {
        let sessions_dir = std::env::var_os("PI_CODING_AGENT_SESSION_DIR")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("PI_CODING_AGENT_DIR").map(|d| PathBuf::from(d).join("sessions")))
            .or_else(|| home_dir().map(|h| h.join(".pi").join("agent").join("sessions")))
            .unwrap_or_else(|| PathBuf::from(".pi/agent/sessions"));
        Pi { program: "pi".into(), sessions_dir }
    }
}

/// Pi names per-cwd session folders `--<cwd with leading / stripped and / replaced by ->--`.
pub fn cwd_slug(cwd: &Path) -> String {
    let s = cwd.to_string_lossy();
    if cfg!(windows) {
        // Here the drive's colon becomes a `-` as well.
        return format!("--{}--", s.trim_matches(['/', '\\']).replace(['/', '\\', ':'], "-"));
    }
    let trimmed = s.trim_matches('/');
    format!("--{}--", trimmed.replace('/', "-"))
}

fn session_id_from_path(p: &Path) -> Option<String> {
    let stem = p.file_stem()?.to_str()?;
    let (_, id) = stem.rsplit_once('_')?;
    (!id.is_empty()).then(|| id.to_string())
}

fn find_in_dir(dir: &Path, suffix: &str) -> Option<PathBuf> {
    std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .find(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.ends_with(suffix)))
}

impl Pi {
    fn models_store_path(&self) -> Option<PathBuf> {
        // `sessions_dir` is `<agent_dir>/sessions`, so `<agent_dir>/models-store.json` is its sibling.
        self.sessions_dir.parent().map(|d| d.join("models-store.json"))
    }

    fn context_window(&self, provider: Option<&str>, model_id: Option<&str>) -> Option<u64> {
        let model_id = model_id.map(str::trim).filter(|s| !s.is_empty())?;
        let path = self.models_store_path()?;
        lookup_context_window(&path, provider, model_id)
    }

    fn command(&self, spec: &LaunchSpec, session: Option<&str>) -> io::Result<CommandSpec> {
        let mut args = Vec::new();
        if let Some(s) = session {
            args.extend(["--session-id".into(), s.to_string()]);
        }
        args.extend(spec.launch_args(self.model_flag())?);
        if let Some(p) = spec.prompt.as_ref().filter(|p| !p.trim().is_empty()) {
            // `--` so a prompt starting with `-` or `@` is read as a message.
            args.extend(["--".into(), p.clone()]);
        }
        Ok(CommandSpec {
            program: spec.program.clone().unwrap_or_else(|| self.program.clone()),
            args,
            env: Vec::new(),
            cwd: spec.cwd.clone(),
        })
    }
}

impl AgentAdapter for Pi {
    fn id(&self) -> &'static str {
        "pi"
    }

    fn label(&self) -> &'static str {
        "Pi"
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            hooks: false,
            preset_session_id: true,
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

    fn model_flag(&self) -> Option<&'static str> {
        Some("--model")
    }

    fn new_session_id(&self) -> Option<String> {
        crate::claude::uuid_v4().ok()
    }

    fn launch(&self, spec: &LaunchSpec) -> io::Result<CommandSpec> {
        self.command(spec, spec.session_id.as_deref())
    }

    fn resume(&self, spec: &LaunchSpec, session_id: &str) -> io::Result<CommandSpec> {
        self.command(spec, Some(session_id))
    }

    fn transcript_root(&self) -> Option<PathBuf> {
        Some(self.sessions_dir.clone())
    }

    fn transcript_path(&self, session_id: &str, cwd: &Path) -> Option<PathBuf> {
        if session_id.is_empty() || session_id.contains('/') || session_id.contains("..") {
            return None;
        }
        let suffix = format!("_{session_id}.jsonl");
        let slug_dir = self.sessions_dir.join(cwd_slug(cwd));
        if let Some(p) = find_in_dir(&slug_dir, &suffix) {
            return Some(p);
        }
        if let Ok(canon) = std::fs::canonicalize(cwd) {
            let canon_dir = self.sessions_dir.join(cwd_slug(&canon));
            if canon_dir != slug_dir {
                if let Some(p) = find_in_dir(&canon_dir, &suffix) {
                    return Some(p);
                }
            }
        }
        // Fallback: scan sibling cwd directories.
        let entries = std::fs::read_dir(&self.sessions_dir).ok()?;
        for e in entries.flatten() {
            let d = e.path();
            if d.is_dir() {
                if let Some(p) = find_in_dir(&d, &suffix) {
                    return Some(p);
                }
            }
        }
        None
    }

    fn find_session(&self, cwd: &Path, started_after_ms: u64) -> Option<SessionRef> {
        let dir = {
            let d = self.sessions_dir.join(cwd_slug(cwd));
            if d.is_dir() {
                d
            } else {
                let canon = std::fs::canonicalize(cwd).ok()?;
                self.sessions_dir.join(cwd_slug(&canon))
            }
        };
        let mut best: Option<(u64, PathBuf, String)> = None;
        for e in std::fs::read_dir(&dir).ok()?.flatten() {
            let p = e.path();
            if p.extension().and_then(|x| x.to_str()) != Some("jsonl") {
                continue;
            }
            let created = std::fs::metadata(&p)
                .and_then(|m| m.created().or_else(|_| m.modified()))
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_millis() as u64)
                .unwrap_or(0);
            if created + 2000 < started_after_ms {
                continue;
            }
            let Some(id) = session_id_from_path(&p) else { continue };
            if best.as_ref().is_none_or(|b| created < b.0) {
                best = Some((created, p, id));
            }
        }
        best.map(|(_, p, id)| SessionRef { session_id: id, transcript: Some(p) })
    }

    fn read_chat(&self, transcript: &Path, before: Option<u64>, max_messages: usize) -> io::Result<ChatPage> {
        chat::read_page(transcript, before, max_messages, &parse_chat_line)
    }

    fn read_chat_since(&self, transcript: &Path, after: u64, max_messages: usize) -> io::Result<ChatPage> {
        chat::read_since(transcript, after, max_messages, &parse_chat_line)
    }

    fn rename_prompt_command(&self, prompt: &str, model: Option<&str>) -> Option<CommandSpec> {
        let mut args = vec!["-p".into(), "--no-session".into(), "--no-tools".into()];
        if let Some(m) = model.map(str::trim).filter(|m| !m.is_empty()) {
            args.extend(["--model".into(), m.to_string()]);
        }
        args.extend(["--".into(), prompt.to_string()]);
        Some(CommandSpec { program: self.program.clone(), args, env: Vec::new(), cwd: std::env::temp_dir() })
    }

    fn transcript_model_id(&self, transcript: &Path) -> io::Result<Option<String>> {
        let mut r = ReverseLines::open(transcript, None)?;
        while let Some((_, line)) = r.next_line()? {
            if r.bytes_read > chat::SCAN_BUDGET {
                break;
            }
            if !contains(&line, b"\"model") {
                continue;
            }
            let Ok(v) = serde_json::from_slice::<Value>(&line) else { continue };
            match v.get("type").and_then(Value::as_str) {
                Some("message") => {
                    if let Some(m) =
                        v.pointer("/message/model").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
                    {
                        return Ok(Some(m.to_string()));
                    }
                }
                Some("model_change") => {
                    if let Some(m) = v.get("modelId").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()) {
                        return Ok(Some(m.to_string()));
                    }
                }
                _ => {}
            }
        }
        Ok(None)
    }

    fn context_usage(&self, transcript: &Path) -> io::Result<Option<ContextUsage>> {
        let mut r = ReverseLines::open(transcript, None)?;
        while let Some((_, line)) = r.next_line()? {
            if r.bytes_read > chat::SCAN_BUDGET {
                break;
            }
            if contains(&line, b"\"usage\"") {
                let Ok(v) = serde_json::from_slice::<Value>(&line) else { continue };
                let msg = &v["message"];
                let win = self.context_window(
                    msg.get("provider").and_then(Value::as_str),
                    msg.get("model").and_then(Value::as_str),
                );
                if let Some(u) = usage_from_message(msg, win).and_then(|u| u.context) {
                    return Ok(Some(u));
                }
            }
        }
        Ok(None)
    }

    fn turn_state(&self, transcript: &Path) -> io::Result<TurnState> {
        let mut r = ReverseLines::open(transcript, None)?;
        while let Some((_, line)) = r.next_line()? {
            if r.bytes_read > chat::SCAN_BUDGET {
                break;
            }
            if !contains(&line, b"\"message\"") {
                continue;
            }
            let Ok(v) = serde_json::from_slice::<Value>(&line) else { continue };
            if v.get("type").and_then(Value::as_str) != Some("message") {
                continue;
            }
            let role = v.pointer("/message/role").and_then(Value::as_str);
            match role {
                Some("assistant") => {
                    let stop = v.pointer("/message/stopReason").and_then(Value::as_str);
                    return Ok(match stop {
                        Some("stop" | "length" | "error") => TurnState::Ended,
                        Some("aborted") => TurnState::Interrupted,
                        _ => TurnState::InProgress,
                    });
                }
                Some("user" | "toolResult") => return Ok(TurnState::InProgress),
                _ => {}
            }
        }
        Ok(TurnState::Unknown)
    }

    fn log_events(&self, card_id: &str, log: &Path, after: u64) -> io::Result<(Vec<NormalizedEvent>, u64)> {
        let (lines, next) = lines_after(log, after, chat::SCAN_BUDGET)?;
        let sid = session_id_from_path(log);
        let mut out = Vec::new();
        let now = now_ms();
        for (_, line) in lines {
            let Ok(v) = serde_json::from_slice::<Value>(&line) else { continue };
            for kind in log_events_for_entry_with(&v, |p, m| self.context_window(p, m)) {
                out.push(NormalizedEvent {
                    card_id: card_id.to_string(),
                    agent_id: "pi".into(),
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

#[derive(Default)]
struct ModelsCache {
    path: PathBuf,
    modified: Option<SystemTime>,
    len: u64,
    by_provider: HashMap<(String, String), u64>,
    by_id: HashMap<String, u64>,
}

fn lookup_context_window(path: &Path, provider: Option<&str>, model_id: &str) -> Option<u64> {
    static CACHE: OnceLock<Mutex<ModelsCache>> = OnceLock::new();
    let meta = std::fs::metadata(path).ok()?;
    let modified = meta.modified().ok();
    let len = meta.len();
    let mut cache = CACHE.get_or_init(|| Mutex::new(ModelsCache::default())).lock().unwrap();
    if cache.path != path || cache.modified != modified || cache.len != len {
        let mut by_provider = HashMap::new();
        let mut by_id = HashMap::new();
        if let Ok(bytes) = std::fs::read(path) {
            if let Ok(Value::Object(root)) = serde_json::from_slice::<Value>(&bytes) {
                for (prov, entry) in root {
                    let Some(models) = entry.get("models").and_then(Value::as_array) else { continue };
                    for m in models {
                        let Some(id) = m.get("id").and_then(Value::as_str) else { continue };
                        let Some(win) = m.get("contextWindow").and_then(Value::as_u64).filter(|w| *w > 0) else {
                            continue;
                        };
                        by_provider.insert((prov.clone(), id.to_string()), win);
                        by_id.entry(id.to_string()).or_insert(win);
                        if let Some(stripped) = id.strip_prefix('~') {
                            by_id.entry(stripped.to_string()).or_insert(win);
                        }
                    }
                }
            }
        }
        *cache = ModelsCache { path: path.to_path_buf(), modified, len, by_provider, by_id };
    }
    if let Some(p) = provider {
        if let Some(&w) = cache.by_provider.get(&(p.to_string(), model_id.to_string())) {
            return Some(w);
        }
    }
    cache.by_id.get(model_id).copied()
}

fn usage_from_message(msg: &Value, window_tokens: Option<u64>) -> Option<UsageSnapshot> {
    let model_id =
        msg.get("model").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
    let u = msg.get("usage");
    let input = u.and_then(|u| u.get("input")).and_then(Value::as_u64).unwrap_or(0);
    let cache_read = u.and_then(|u| u.get("cacheRead")).and_then(Value::as_u64).unwrap_or(0);
    let cache_write = u.and_then(|u| u.get("cacheWrite")).and_then(Value::as_u64).unwrap_or(0);
    let used = input.saturating_add(cache_read).saturating_add(cache_write);
    let used_percent = window_tokens.filter(|&w| w > 0).map(|w| (used as f64 / w as f64) * 100.0);
    let context = (used > 0).then_some(ContextUsage {
        used_tokens: used,
        window_tokens,
        used_percent,
        source: UsageSource::Transcript,
    });
    let cost_usd = u.and_then(|u| u.pointer("/cost/total")).and_then(Value::as_f64).filter(|c| *c > 0.0);
    if model_id.is_none() && context.is_none() {
        return None;
    }
    Some(UsageSnapshot {
        context,
        rate_limits: None,
        model_id,
        model_name: None,
        session_name: None,
        cost_usd,
        agent_version: None,
    })
}

fn extract_text(content: Option<&Value>) -> Option<String> {
    match content {
        Some(Value::String(s)) => {
            let t = s.trim();
            (!t.is_empty()).then(|| t.to_string())
        }
        Some(Value::Array(arr)) => {
            let texts: Vec<&str> = arr
                .iter()
                .filter(|p| p.get("type").and_then(Value::as_str) == Some("text"))
                .filter_map(|p| p.get("text").and_then(Value::as_str))
                .map(str::trim)
                .filter(|t| !t.is_empty())
                .collect();
            (!texts.is_empty()).then(|| texts.join("\n\n"))
        }
        _ => None,
    }
}

fn tool_summary(name: &str, args: Option<&Value>) -> String {
    let Some(obj) = args.and_then(Value::as_object) else { return name.to_string() };
    let pick = |k: &str| obj.get(k).and_then(Value::as_str).filter(|s| !s.trim().is_empty());
    let detail = pick("command").or_else(|| pick("path")).or_else(|| pick("file_path")).or_else(|| pick("query"));
    match detail {
        Some(d) => format!("{name}: {}", one_line(d, 100)),
        None => name.to_string(),
    }
}

/// One Pi JSONL entry → zero or more status/usage events.
pub fn log_events_for_entry(v: &Value) -> Vec<AgentEvent> {
    log_events_for_entry_with(v, |_, _| None)
}

fn log_events_for_entry_with(
    v: &Value,
    window_for: impl Fn(Option<&str>, Option<&str>) -> Option<u64>,
) -> Vec<AgentEvent> {
    let Some(t) = v.get("type").and_then(Value::as_str) else { return Vec::new() };
    let mut out = Vec::new();
    match t {
        "session" => {
            out.push(AgentEvent::SessionStarted { source: SessionSource::Startup, model: None });
        }
        "model_change" => {
            if let Some(m) = v.get("modelId").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()) {
                out.push(AgentEvent::Usage {
                    usage: UsageSnapshot {
                        context: None,
                        rate_limits: None,
                        model_id: Some(m.to_string()),
                        model_name: None,
                        session_name: None,
                        cost_usd: None,
                        agent_version: None,
                    },
                });
            }
        }
        "message" => {
            let Some(msg) = v.get("message") else { return out };
            match msg.get("role").and_then(Value::as_str) {
                Some("user") => {
                    let prompt = extract_text(msg.get("content"));
                    out.push(AgentEvent::TurnStarted { prompt });
                }
                Some("assistant") => {
                    let win = window_for(
                        msg.get("provider").and_then(Value::as_str),
                        msg.get("model").and_then(Value::as_str),
                    );
                    if let Some(usage) = usage_from_message(msg, win) {
                        out.push(AgentEvent::Usage { usage });
                    }
                    if let Some(arr) = msg.get("content").and_then(Value::as_array) {
                        for part in arr {
                            if part.get("type").and_then(Value::as_str) == Some("toolCall") {
                                let name = part.get("name").and_then(Value::as_str).unwrap_or("tool").to_string();
                                let summary = tool_summary(&name, part.get("arguments"));
                                let id = part.get("id").and_then(Value::as_str).map(str::to_string);
                                out.push(AgentEvent::ToolStarted { tool: name, summary, tool_use_id: id });
                            }
                        }
                    }
                    match msg.get("stopReason").and_then(Value::as_str) {
                        Some("stop" | "length") => {
                            let last_message = extract_text(msg.get("content"));
                            out.push(AgentEvent::TurnFinished { last_message, error: None, background_tasks: 0 });
                        }
                        Some("error" | "aborted") => {
                            let err = msg
                                .get("errorMessage")
                                .and_then(Value::as_str)
                                .map(str::to_string)
                                .or_else(|| msg.get("stopReason").and_then(Value::as_str).map(str::to_string));
                            out.push(AgentEvent::TurnFinished { last_message: None, error: err, background_tasks: 0 });
                        }
                        _ => {}
                    }
                }
                Some("toolResult") => {
                    let name = msg.get("toolName").and_then(Value::as_str).unwrap_or("tool").to_string();
                    let id = msg.get("toolCallId").and_then(Value::as_str).map(str::to_string);
                    let is_err = msg.get("isError").and_then(Value::as_bool).unwrap_or(false);
                    out.push(AgentEvent::ToolFinished { tool: name, tool_use_id: id, ok: !is_err, interrupted: false });
                }
                _ => {}
            }
        }
        _ => {}
    }
    out
}

fn parse_chat_line(line: &[u8], off: u64) -> Option<Line> {
    if !contains(line, b"\"message\"") {
        return None;
    }
    let v: Value = serde_json::from_slice(line).ok()?;
    if v.get("type").and_then(Value::as_str) != Some("message") {
        return None;
    }
    let msg = v.get("message")?;
    let ts = v.get("timestamp").and_then(Value::as_str).map(str::to_string);
    let key = v.get("id").and_then(Value::as_str).map(str::to_string).unwrap_or_else(|| format!("off-{off}"));
    match msg.get("role").and_then(Value::as_str)? {
        "user" => {
            let text = extract_text(msg.get("content"))?;
            Some(Line { key, role: ChatRole::User, timestamp: ts, model: None, parts: vec![ChatPart::Text { text }] })
        }
        "assistant" => {
            let mut parts = Vec::new();
            let mut has_thinking = false;
            if let Some(arr) = msg.get("content").and_then(Value::as_array) {
                for (i, part) in arr.iter().enumerate() {
                    match part.get("type").and_then(Value::as_str) {
                        Some("thinking") if !has_thinking => {
                            has_thinking = true;
                            parts.push(ChatPart::Thinking);
                        }
                        Some("text") => {
                            if let Some(t) =
                                part.get("text").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
                            {
                                parts.push(ChatPart::Text { text: t.to_string() });
                            }
                        }
                        Some("toolCall") => {
                            let name = part.get("name").and_then(Value::as_str).unwrap_or("tool").to_string();
                            let summary = tool_summary(&name, part.get("arguments"));
                            let id = part
                                .get("id")
                                .and_then(Value::as_str)
                                .map(str::to_string)
                                .unwrap_or_else(|| format!("{key}-tool-{i}"));
                            parts.push(ChatPart::ToolCall { id, name, summary });
                        }
                        _ => {}
                    }
                }
            }
            if parts.is_empty() {
                return None;
            }
            let model = msg.get("model").and_then(Value::as_str).map(str::to_string);
            Some(Line { key, role: ChatRole::Assistant, timestamp: ts, model, parts })
        }
        _ => None,
    }
}
