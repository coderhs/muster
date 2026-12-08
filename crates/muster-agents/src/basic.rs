//! Launch-and-resume adapters for CLIs without structured status (Gemini CLI,
//! Qwen Code). The daemon falls back to terminal activity for their
//! status. Flags come from each CLI's `--help` or documentation.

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
