//! Launch-and-resume adapters for CLIs without structured status (Gemini CLI,
//! Antigravity, Qwen Code, Pi). The daemon falls back to terminal activity for their
//! status. Flags come from each CLI's `--help` or documentation. Only Pi's resume has
//! been run here (see docs/AGENTS.md); the others are unverified.

use std::io;

use crate::adapter::*;
use crate::types::*;

/// Gemini CLI (0.46): `--session-id <uuid>` starts a session with a chosen id,
/// `--resume <id>` resumes, `-i <prompt>` runs a prompt and stays interactive.
#[derive(Debug, Clone)]
pub struct Gemini {
    pub program: String,
}

impl Default for Gemini {
    fn default() -> Self {
        Gemini { program: "gemini".into() }
    }
}

/// Antigravity CLI `agy` (1.2): `--conversation <id>` resumes, `-i <prompt>` runs a
/// prompt interactively, `--add-dir` adds directories. No way to choose an id up front.
#[derive(Debug, Clone)]
pub struct Antigravity {
    pub program: String,
}

impl Default for Antigravity {
    fn default() -> Self {
        Antigravity { program: "agy".into() }
    }
}

/// Qwen Code `qwen` (a Gemini CLI fork, same flags): `--session-id <uuid>` starts a
/// session with a chosen id, `--resume <id>` resumes, `-i <prompt>` runs a prompt and
/// stays interactive.
#[derive(Debug, Clone)]
pub struct Qwen {
    pub program: String,
}

impl Default for Qwen {
    fn default() -> Self {
        Qwen { program: "qwen".into() }
    }
}

/// Pi coding agent `pi`: `--session-id <id>` uses the folder's session with that id,
/// creating it otherwise, so the same flag starts and resumes. The prompt is positional.
#[derive(Debug, Clone)]
pub struct Pi {
    pub program: String,
}

impl Default for Pi {
    fn default() -> Self {
        Pi { program: "pi".into() }
    }
}

fn cmd(program: &str, model_flag: Option<&str>, spec: &LaunchSpec, mut args: Vec<String>) -> io::Result<CommandSpec> {
    args.extend(spec.launch_args(model_flag)?);
    if let Some(p) = spec.prompt.as_ref().filter(|p| !p.trim().is_empty()) {
        args.extend(["-i".into(), p.clone()]);
    }
    Ok(CommandSpec {
        program: spec.program.clone().unwrap_or_else(|| program.to_string()),
        args,
        env: Vec::new(),
        cwd: spec.cwd.clone(),
    })
}

fn caps(preset: bool) -> Capabilities {
    Capabilities {
        preset_session_id: preset,
        resume: true,
        status_source: StatusSource::Terminal,
        ..Capabilities::default()
    }
}

impl AgentAdapter for Gemini {
    fn id(&self) -> &'static str {
        "gemini"
    }
    fn label(&self) -> &'static str {
        "Gemini CLI"
    }
    fn capabilities(&self) -> Capabilities {
        caps(true)
    }
    fn installed(&self) -> bool {
        find_on_path(&self.program).is_some()
    }
    fn model_flag(&self) -> Option<&'static str> {
        Some("-m")
    }
    fn new_session_id(&self) -> Option<String> {
        crate::claude::uuid_v4().ok()
    }
    fn launch(&self, spec: &LaunchSpec) -> io::Result<CommandSpec> {
        let mut a = Vec::new();
        if let Some(s) = &spec.session_id {
            a.extend(["--session-id".into(), s.clone()]);
        }
        cmd(&self.program, self.model_flag(), spec, a)
    }
    fn resume(&self, spec: &LaunchSpec, session_id: &str) -> io::Result<CommandSpec> {
        cmd(&self.program, self.model_flag(), spec, vec!["--resume".into(), session_id.into()])
    }
}

impl AgentAdapter for Antigravity {
    fn id(&self) -> &'static str {
        "antigravity"
    }
    fn label(&self) -> &'static str {
        "Antigravity"
    }
    fn capabilities(&self) -> Capabilities {
        caps(false)
    }
    fn installed(&self) -> bool {
        find_on_path(&self.program).is_some()
    }
    /// `agy --model <model>` (from `--help`).
    fn model_flag(&self) -> Option<&'static str> {
        Some("--model")
    }
    fn launch(&self, spec: &LaunchSpec) -> io::Result<CommandSpec> {
        cmd(&self.program, self.model_flag(), spec, Vec::new())
    }
    fn resume(&self, spec: &LaunchSpec, session_id: &str) -> io::Result<CommandSpec> {
        cmd(&self.program, self.model_flag(), spec, vec!["--conversation".into(), session_id.into()])
    }
}

impl AgentAdapter for Qwen {
    fn id(&self) -> &'static str {
        "qwen"
    }
    fn label(&self) -> &'static str {
        "Qwen Code"
    }
    fn capabilities(&self) -> Capabilities {
        caps(true)
    }
    fn installed(&self) -> bool {
        find_on_path(&self.program).is_some()
    }
    fn model_flag(&self) -> Option<&'static str> {
        Some("-m")
    }
    fn new_session_id(&self) -> Option<String> {
        crate::claude::uuid_v4().ok()
    }
    fn launch(&self, spec: &LaunchSpec) -> io::Result<CommandSpec> {
        let mut a = Vec::new();
        if let Some(s) = &spec.session_id {
            a.extend(["--session-id".into(), s.clone()]);
        }
        cmd(&self.program, self.model_flag(), spec, a)
    }
    fn resume(&self, spec: &LaunchSpec, session_id: &str) -> io::Result<CommandSpec> {
        cmd(&self.program, self.model_flag(), spec, vec!["--resume".into(), session_id.into()])
    }
}

impl Pi {
    fn command(&self, spec: &LaunchSpec, session_id: Option<&str>) -> io::Result<CommandSpec> {
        let mut args = Vec::new();
        if let Some(s) = session_id {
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
        caps(true)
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
}
