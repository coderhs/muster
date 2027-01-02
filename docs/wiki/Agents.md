# Agents

Muster starts each agent's own command-line tool. It does not replace or wrap the
agent's interface. How much Muster knows about a card depends on what the tool
exposes.

## Summary

| | Claude Code | Codex | Cursor | opencode | Gemini | Antigravity | Qwen Code | Pi | Shell |
|---|---|---|---|---|---|---|---|---|---|
| Start with a prompt | yes | yes | yes | yes | yes | yes | yes | yes | command |
| Resume | yes | yes | yes | yes | yes | yes | yes | yes | – |
| Status from | hooks | its session log | hooks | terminal activity and its local API | terminal activity | its session log | terminal activity | its session log | terminal activity |
| "Needs you" | yes | no | at startup only | no | no | questions (`ask_question`) | no | no | – |
| Answer approvals from the card | yes | no | no | no | no | no | no | no | – |
| Chat view | yes | yes | text only | yes | no | yes | no | yes | – |
| Context meter | yes | yes | tokens | tokens | no | tokens | no | yes | – |
| Usage limits | yes | from its log | no | no | no | yes | no | no | – |
| Model on the card | yes | yes | yes | yes | no | yes | no | yes | – |
| Choose the model (`--model`) | yes | yes | yes | **no** | yes | yes | yes | yes | – |
| Signed-in check | yes | yes | yes | yes | yes | no | no | no | – |

Cards whose status comes from terminal activity are Running while the terminal produces
output and Idle once it has been quiet for a while. They do not show "Needs you" or
"Done" for the agent's work, so an agent waiting for an answer looks idle. A Codex or
Cursor card waiting at an approval prompt stays Running. "At startup only" means Cursor
has not started its session in time, for example because it is at a startup prompt.

How well each row has been confirmed against the real tool is recorded in
[`docs/AGENTS.md`](../AGENTS.md). Claude Code and Cursor were run for real; the others
are partly built from their documentation.

## Claude Code, the deepest integration

- **No config edits.** Muster starts Claude with a generated settings file for that
  launch only. Your `~/.claude` is not touched.
- **Session id.** Muster chooses the session id, so it can resume the conversation
  later with `--resume`.
- **Hooks.** Events such as prompt submitted, tool approval requested and turn
  finished set the card's status.
- **Approvals.** A permission request appears on the card and in the terminal at the
  same time. Whichever is answered first wins.
- **Questions and plans.** Can be answered from the card.
- **Usage limits.** Read from the status-line data Claude provides. If you already
  have a status line, Muster passes the data on to it. Each session reports the limits
  from its own last request, so Muster merges every card's reports per window instead of
  taking the latest one: a session left idle for hours can no longer roll the numbers
  back or hide the 5-hour window.

## Antigravity usage limits

Antigravity gives its status line the account's remaining quota, so Muster starts each
Antigravity card with a status line of its own, for that launch only. Your
`~/.gemini/antigravity-cli/settings.json` is not changed, the built-in status line stays
on screen, and if you have your own status line command Muster passes the data on to it.

Gemini models and the Claude and GPT models have separate 5-hour and weekly limits, so
the tracker shows up to four bars. They appear once an Antigravity card has started, and
need `agy` 1.5.8 or newer. Cards already running when you update Muster report nothing
until they are started again.
- **Instructions.** Muster adds a short note and a `muster` skill so the agent knows
  how to read linked cards and message other agents.

## Other agents

- **Cursor**: hooks through a generated plug-in folder. Approvals stay in the terminal.
- **Codex**: status is read from the session log Codex writes. Hooks are off.
- **opencode**: Muster asks opencode's local API at status changes and when the chat
  view opens, not continuously.
- **Antigravity**: status, model, context tokens and chat are read from its transcript
  log (`~/.gemini/antigravity-cli/brain/<id>/.system_generated/logs/transcript.jsonl`),
  and sessions are matched from `conversation_summaries.db` (or `history.jsonl`) so
  cards can be resumed with `--conversation`.
- **Pi**: started with a session id Muster picks (`--session-id`), so it resumes.
  Status, model, context percentage (using `contextWindow` from
  `~/.pi/agent/models-store.json`) and chat are read from its session log under
  `~/.pi/agent/sessions`.
- **Gemini, Qwen Code**: started with a session id Muster picks and resumed; status
  comes from terminal activity.
- **Shell**: a plain terminal card, optionally running a command.

## Choosing a model

`muster card new ... --model ID` and `muster spawn ... --model ID` start the card's
agent with that model instead of its default. Muster passes the id unchanged to the
agent's own option, so use the id the agent itself accepts:

| Agent | Option | Example id |
|---|---|---|
| Claude Code | `--model` | `claude-opus-5-5`, or an alias such as `opus` |
| Codex | `-m` | `gpt-5.5` |
| Cursor | `--model` | `sonnet-4-thinking` (`cursor-agent --list-models`) |
| Gemini, Qwen Code | `-m` | the model name |
| Antigravity | `--model` | `agy models` lists them |
| Pi | `--model` | `openrouter/qwen/qwen3-coder` (`provider/id`) |
| GitHub Copilot | `--model` | from GitHub's documentation, not checked |

Without `--model` the agent uses its own default, and a spawned card does not take its
parent's model. The card shows the chosen model until the agent reports the one it is
running, and `muster context list` and `context read --summary` include it.

**opencode is not supported.** opencode 2's full-screen interface, the one Muster
starts, has no model option (`opencode -m` fails with "Unrecognized flag"); only
`opencode run` and `opencode mini` take one. Muster refuses `--model` for opencode
cards with a clear error, and an opencode card uses the model opencode would pick
itself (the last one used). To run an OpenRouter model of your choice, use **Pi**,
which reaches the same OpenRouter models: `--agent pi --model openrouter/<model>`.
Grok and the shell refuse `--model` too.

## Sign-in check

The tracker's agents panel says whether each tool is signed in. Muster looks only at
local state and never reads a token: Claude Code's account entry in `~/.claude.json`,
`codex login status`, the signed-in user in `~/.cursor/cli-config.json`, Gemini CLI's
settings and whether its login file exists, and the provider names in opencode's
database. Antigravity keeps its login somewhere Muster cannot see, so it shows
"Sign-in unknown". Cursor, Gemini and opencode keep plan usage on their servers only, so
no limits are shown for them.

## Adding an agent

An adapter lives in `crates/muster-agents`. It answers a small set of questions: how
to launch, how to resume, how to install hooks for one launch, how to turn the tool's
events into Muster events, and where the transcript is. Add the adapter, register it
in the daemon's agent list, and record what was verified in `docs/AGENTS.md`. The
checklist and the list of files to change are at the end of
[`docs/AGENTS.md`](../AGENTS.md#files-to-change).
