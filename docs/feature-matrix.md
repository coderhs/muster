# Agent Feature Matrix

Side-by-side comparison of every feature Muster supports across agent CLIs, followed by what we expect from **Antigravity** once it moves beyond basic session-log integration.

For low-level verification details per CLI, see [`docs/AGENTS.md`](./AGENTS.md).

**Legend:** `✅` Available · `❌` Not available · `⚠️` Partial (see notes below the table)

---

## Feature Matrix

### Launch & Sessions

| Feature | Claude Code | Codex | Cursor | Antigravity | Pi | opencode | Gemini CLI | Qwen Code | Copilot | Grok | Shell |
|---|---|---|---|---|---|---|---|---|---|---|---|
| Launch with initial prompt | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ❌ | ❌ | ⚠️ |
| Choose model (`--model` / `-m`) | ✅ | ✅ | ✅ | ✅ | ✅ | ❌ | ✅ | ✅ | ✅ | ❌ | ❌ |
| Preset session ID (Muster-chosen) | ✅ | ❌ | ❌ | ❌ | ✅ | ✅ | ✅ | ✅ | ❌ | ❌ | ❌ |
| Session discovery (match existing session on disk) | ❌ | ✅ | ❌ | ✅ | ✅ | ❌ | ❌ | ❌ | ❌ | ❌ | ❌ |
| Resume session | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ❌ | ❌ | ❌ |
| Per-launch standing instructions (Muster CLI/context) | ✅ | ✅ | ✅ | ❌ | ❌ | ❌ | ❌ | ❌ | ❌ | ❌ | ❌ |
| Per-launch `muster` skill / plugin | ✅ | ❌ | ✅ | ❌ | ❌ | ❌ | ❌ | ❌ | ❌ | ❌ | ❌ |
| Never edits agent's own config | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |

### Live Status & Attention

| Feature | Claude Code | Codex | Cursor | Antigravity | Pi | opencode | Gemini CLI | Qwen Code | Copilot | Grok | Shell |
|---|---|---|---|---|---|---|---|---|---|---|---|
| Structured turn status (`running` / `done` / `idle`) | ✅ | ✅ | ✅ | ✅ | ✅ | ⚠️ | ❌ | ❌ | ❌ | ❌ | ❌ |
| Lifecycle hooks integration (`muster-hook`) | ✅ | ❌ | ✅ | ❌ | ❌ | ❌ | ❌ | ❌ | ❌ | ❌ | ❌ |
| Session-log status tailing | ❌ | ✅ | ❌ | ✅ | ✅ | ❌ | ❌ | ❌ | ❌ | ❌ | ❌ |
| Turn-state recovery (e.g. Escape / interrupt) | ✅ | ✅ | ✅ | ✅ | ✅ | ❌ | ❌ | ❌ | ❌ | ❌ | ❌ |
| **"Needs you"** — tool permission prompts | ✅ | ❌ | ❌ | ❌ | ❌ | ❌ | ❌ | ❌ | ❌ | ❌ | ❌ |
| **"Needs you"** — interactive questions (`AskUserQuestion` / `ask_question`) | ✅ | ❌ | ❌ | ✅ | ❌ | ❌ | ❌ | ❌ | ❌ | ❌ | ❌ |
| **"Needs you"** — plan review (`ExitPlanMode`) | ✅ | ❌ | ❌ | ❌ | ❌ | ❌ | ❌ | ❌ | ❌ | ❌ | ❌ |
| **"Needs you"** — startup prompt / stuck launch | ✅ | ❌ | ⚠️ | ❌ | ❌ | ❌ | ❌ | ❌ | ❌ | ❌ | ❌ |

### Interactive Card Controls (Board & Mobile)

| Feature | Claude Code | Codex | Cursor | Antigravity | Pi | opencode | Gemini CLI | Qwen Code | Copilot | Grok | Shell |
|---|---|---|---|---|---|---|---|---|---|---|---|
| Visual tool approval bar (Allow / Deny / Remember) | ✅ | ❌ | ❌ | ❌ | ❌ | ❌ | ❌ | ❌ | ❌ | ❌ | ❌ |
| Visual question cards (display questions & options) | ✅ | ❌ | ❌ | ❌ | ❌ | ❌ | ❌ | ❌ | ❌ | ❌ | ❌ |
| Answer questions directly from card / mobile | ✅ | ❌ | ❌ | ❌ | ❌ | ❌ | ❌ | ❌ | ❌ | ❌ | ❌ |
| Visual plan review & approve/send-back from card | ✅ | ❌ | ❌ | ❌ | ❌ | ❌ | ❌ | ❌ | ❌ | ❌ | ❌ |
| Terminal-key approval fallback (`1` / `Escape`) | ✅ | ❌ | ❌ | ❌ | ❌ | ❌ | ❌ | ❌ | ❌ | ❌ | ❌ |

### Chat, Context, Usage & Accounts

| Feature | Claude Code | Codex | Cursor | Antigravity | Pi | opencode | Gemini CLI | Qwen Code | Copilot | Grok | Shell |
|---|---|---|---|---|---|---|---|---|---|---|---|
| Chat view (transcript reader) | ✅ | ✅ | ⚠️ | ✅ | ✅ | ✅ | ❌ | ❌ | ❌ | ❌ | ❌ |
| Active model shown on card | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ❌ | ❌ | ❌ | ❌ | ❌ |
| Context usage (tokens) | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ❌ | ❌ | ❌ | ❌ | ❌ |
| Context meter (% of window) | ✅ | ✅ | ❌ | ❌ | ✅ | ❌ | ❌ | ❌ | ❌ | ❌ | ❌ |
| Subscription rate limits / quota | ✅ | ✅ | ❌ | ❌ | ❌ | ❌ | ❌ | ❌ | ❌ | ❌ | ❌ |
| Account sign-in status check | ✅ | ✅ | ✅ | ❌ | ❌ | ✅ | ✅ | ❌ | ❌ | ❌ | ❌ |
| Default model detected from local config | ✅ | ✅ | ✅ | ✅ | ❌ | ❌ | ✅ | ❌ | ❌ | ❌ | ❌ |
| AI auto-rename (`card.aiRename`) | ✅ | ❌ | ❌ | ✅ | ✅ | ❌ | ❌ | ❌ | ❌ | ❌ | ❌ |

### Notes on Partial (`⚠️`) Support

- **Shell — Launch with initial prompt:** Runs a shell command rather than an AI prompt.
- **opencode — Structured turn status:** Uses terminal activity plus local API polling at status transitions (not continuous hooks or log tailing).
- **Cursor — "Needs you" at startup:** Only flags `needs_you` if Cursor stalls at a startup prompt; mid-turn tool approvals stay `running`.
- **Cursor — Chat view:** Text messages only (tool calls are not included).

---

## Antigravity: Expected Features (Beyond a Basic Launcher)

Antigravity (`agy`) is already past a basic launcher: `crates/muster-agents/src/antigravity.rs` discovers sessions from `conversation_summaries.db` / `history.jsonl`, resumes with `--conversation`, tails `transcript.jsonl` for `running`/`done`/`needs_you` (on `ask_question`), renders the Chat view, tracks model + context tokens, and supports one-shot AI auto-rename (`agy --print`).

However, several gaps remain compared to Claude Code:

### 1. Achievable Today (No Upstream `agy` Changes Needed)

These can be implemented directly in Muster using what `agy` already writes to disk or exposes via CLI:

1. **Context window percentage (%)**
   - `PLANNER_RESPONSE` reports `input_tokens` and `cache_read_tokens`, but not the model's window size.
   - **Expected behavior:** Map known Antigravity model IDs (or read model metadata from `agy models`) to their context window size so the card shows a full percentage meter like Claude Code, Codex, and Pi.

2. **Account sign-in & quota visibility**
   - `agy usage` exists as a CLI subcommand, and `~/.gemini/antigravity-cli/settings.json` already provides `default_model`.
   - **Expected behavior:** Check local sign-in state and/or parse `agy usage` output (if non-interactive and token-safe) so the Agents panel does not report "Sign-in unknown" / "no local usage record".

### 2. Requires Deeper `agy` Integration (Hooks, ACP, or Terminal Fallback)

These bring Antigravity to full parity with Claude Code's interactive card experience:

3. **Answer visual questions from the card & mobile (like Claude Code)**
   - **Why it doesn't work today:** Antigravity's `ask_question` tool calls are now surfaced as `needs_you` ("question") on the card and tracker, while the interactive prompt stays in the terminal. Claude Code's `PermissionRequest` hook holds open while the terminal prompt is displayed and accepts `{ behavior: "allow", updatedInput: { ...input, answers } }`. Antigravity's `hooks.json` has `PreToolUse` (which can only `allow`/`deny`/`ask`/`force_ask` or `overwrite` args before execution), **not** a `PermissionRequest` hook that accepts user answers for `ask_question`, and `agy` has no `--plugin-dir` flag for per-launch hook injection without touching `.agents/hooks.json` or `~/.gemini/config/`.
   - **Known conflict:** with `agy` 1.5.27, another app's `PreToolUse` hook that matches `ask_question` and returns `ask` keeps the terminal question picker from opening. See [`docs/AGENTS.md`](./AGENTS.md).
   - **Expected paths:**
     - **Ideal:** Upstream `agy` adds per-launch hook wiring (via `--settings` or `--plugin-dir`) + a `PermissionRequest` hook that accepts `ask_question` answers and tool approval decisions.
     - **Alternative:** Explore `agy acp` (Agent Client Protocol stdio server) or reliable terminal key-input fallback for single-select `ask_question` prompts.

4. **Tool permission `needs_you` detection & card Allow/Deny**
   - In `transcript.jsonl`, a tool waiting for terminal approval (e.g. `run_command`) looks identical to a tool that is actively running.
   - **Expected behavior:** Once per-launch hooks (or ACP) are available, surface tool permission prompts as `needs_you` with Allow / Deny / Always Allow buttons on the card.

5. **Per-launch standing instructions & `muster` skill**
   - Claude Code (`--append-system-prompt-file`, `--plugin-dir`), Codex (`-c developer_instructions=...`), and Cursor (`--plugin-dir`) receive Muster CLI instructions without editing repo or user config.
   - **Expected behavior:** Inject Muster standing instructions and the `muster` skill per launch (e.g. via `agy --settings` or a future `--append-system-prompt` / `--plugin-dir` flag) so Antigravity cards can use the `muster` CLI out of the box.

6. **Preset session ID on launch**
   - Currently Muster matches Antigravity sessions after launch using `workspace_uris` + timestamp in `conversation_summaries.db`, which can be ambiguous if two cards start in the same folder at the same time.
   - **Expected behavior:** Pass a Muster-generated session ID on launch if `agy` adds a `--session-id` flag.
