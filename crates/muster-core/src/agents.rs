//! Launch commands for agent CLIs.
//!
//! The daemon uses the adapters in `crates/muster-agents` for agents they cover
//! (Claude Code); [`launch_command`] is the plain fallback for the rest.

use muster_proto::Agent;

pub struct AgentInfo {
    pub id: &'static str,
    pub label: &'static str,
    pub color: &'static str,
    /// Executable looked up on the login shell's PATH; `None` for the shell.
    pub command: Option<&'static str>,
    /// The option that chooses the model, for agents launched through
    /// [`launch_command`] (adapters declare their own).
    pub model_flag: Option<&'static str>,
}

pub const AGENTS: &[AgentInfo] = &[
    AgentInfo { id: "claude", label: "Claude Code", color: "#d97757", command: Some("claude"), model_flag: None },
    AgentInfo { id: "codex", label: "Codex", color: "#10a37f", command: Some("codex"), model_flag: None },
    AgentInfo { id: "cursor", label: "Cursor", color: "#7c7c7c", command: Some("cursor-agent"), model_flag: None },
    AgentInfo { id: "opencode", label: "opencode", color: "#f5a623", command: Some("opencode"), model_flag: None },
    AgentInfo { id: "antigravity", label: "Antigravity", color: "#4285f4", command: Some("agy"), model_flag: None },
    AgentInfo { id: "gemini", label: "Gemini", color: "#8e75b2", command: Some("gemini"), model_flag: None },
    AgentInfo {
        id: "copilot",
        label: "GitHub Copilot",
        color: "#6e40c9",
        command: Some("copilot"),
        model_flag: Some("--model"),
    },
    AgentInfo { id: "grok", label: "Grok", color: "#222222", command: Some("grok"), model_flag: None },
    AgentInfo { id: "qwen", label: "Qwen Code", color: "#615ced", command: Some("qwen"), model_flag: None },
    AgentInfo { id: "pi", label: "Pi", color: "#3b9e8f", command: Some("pi"), model_flag: None },
    AgentInfo { id: "shell", label: "Shell", color: "#888888", command: None, model_flag: None },
];

pub fn find(id: &str) -> Option<&'static AgentInfo> {
    AGENTS.iter().find(|a| a.id == id)
}

/// The argv to run inside the user's login shell for this agent, or `None`
/// for a plain interactive shell. Errors for unknown agents.
pub fn launch_command(
    agent_id: &str,
    prompt: Option<&str>,
    agent_session_id: Option<&str>,
    model: Option<&str>,
) -> Result<Option<Vec<String>>, String> {
    let info = find(agent_id).ok_or_else(|| format!("unknown agent {agent_id}"))?;
    if let (Some(m), None) = (model, info.model_flag) {
        return Err(format!("{} has no option to choose a model (the card asks for {m})", info.label));
    }
    let Some(cmd) = info.command else { return Ok(None) };
    let mut argv = vec![cmd.to_string()];
    if let (Some(m), Some(flag)) = (model, info.model_flag) {
        argv.extend([flag.to_string(), m.to_string()]);
    }
    let prompt = prompt.map(str::trim).filter(|p| !p.is_empty());
    match agent_id {
        "claude" => {
            if let Some(sid) = agent_session_id {
                argv.extend(["--resume".to_string(), sid.to_string()]);
            } else if let Some(p) = prompt {
                argv.push(p.to_string());
            }
        }
        "codex" => {
            if let Some(sid) = agent_session_id {
                argv.extend(["resume".to_string(), sid.to_string()]);
            } else if let Some(p) = prompt {
                argv.push(p.to_string());
            }
        }
        // cursor-agent takes an initial prompt as a positional argument.
        "cursor" => {
            if let Some(p) = prompt {
                argv.push(p.to_string());
            }
        }
        _ => {}
    }
    Ok(Some(argv))
}

/// Checks a model id given for a card: trimmed, 1 to 128 characters, no spaces or
/// control characters, and not starting with `-` (it would be read as an option).
/// Returns the trimmed id.
pub fn check_model(model: &str) -> Result<String, String> {
    let m = model.trim();
    if m.is_empty() {
        return Err("the model id is empty".into());
    }
    if m.chars().count() > 128 {
        return Err("the model id is longer than 128 characters".into());
    }
    if m.starts_with('-') || m.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(format!("{m:?} is not a model id (no spaces, and it may not start with -)"));
    }
    Ok(m.to_string())
}

pub fn list(installed: impl Fn(&str) -> bool) -> Vec<Agent> {
    AGENTS
        .iter()
        .map(|a| Agent {
            id: a.id.to_string(),
            label: a.label.to_string(),
            color: a.color.to_string(),
            installed: a.command.map(&installed).unwrap_or(true),
            capabilities: None,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands() {
        assert_eq!(launch_command("shell", Some("x"), None, None).unwrap(), None);
        assert_eq!(launch_command("claude", Some(" fix it "), None, None).unwrap().unwrap(), ["claude", "fix it"]);
        assert_eq!(
            launch_command("claude", Some("x"), Some("s1"), None).unwrap().unwrap(),
            ["claude", "--resume", "s1"]
        );
        assert_eq!(launch_command("opencode", Some("x"), None, None).unwrap().unwrap(), ["opencode"]);
        assert!(launch_command("custom:foo", None, None, None).is_err());
        // Models, for the agents launched only through this table.
        assert_eq!(
            launch_command("copilot", None, None, Some("model-a")).unwrap().unwrap(),
            ["copilot", "--model", "model-a"]
        );
        assert_eq!(launch_command("copilot", None, None, None).unwrap().unwrap(), ["copilot"]);
        assert!(launch_command("grok", None, None, Some("model-a"))
            .unwrap_err()
            .contains("no option to choose a model"));
        assert!(launch_command("shell", None, None, Some("model-a")).is_err());
    }

    #[test]
    fn model_ids() {
        assert_eq!(check_model(" model-a ").unwrap(), "model-a");
        assert_eq!(check_model("provider/model-b:latest").unwrap(), "provider/model-b:latest");
        assert_eq!(check_model("model[1m]").unwrap(), "model[1m]");
        for bad in ["", "  ", "-x", "--help", "two words", "a\nb", &"m".repeat(129)] {
            assert!(check_model(bad).is_err(), "{bad:?}");
        }
    }
}
