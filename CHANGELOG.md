# Changelog

Notable changes in each Muster release. Releases are on the [releases page](https://github.com/coderhs/muster/releases).

## Unreleased

### New

- **Usage limits for Antigravity.** The tracker shows how much of the 5-hour and weekly limits is used, separately for Gemini models and for Claude and GPT models. The numbers appear a few seconds after an Antigravity card starts and need `agy` 1.5.8 or newer; cards that were already running have to be restarted once.

## v0.1.20 (2026-12-22)

### Changes

- **Hovering a grouped card no longer dims the other cards.** The group's colored border is enough.
- **Cleaner arrow on group stacks.** The text arrow is now a small chevron that turns when you open or close the stack.

## v0.1.19 (2026-12-19)

### New

- **Resize board columns.** Drag a column's right edge to make it wider or narrower; double-click the edge to reset it. The width is remembered.
- **Rename, recolor or delete a card group.** Use the pencil on a stack, or right-click a grouped card and choose **Group…**. Deleting a group asks first, then deletes all of its cards and ends their sessions.

### Fixes

- **Long card text no longer stretches a column.**

## v0.1.18 (2026-12-19)

### New

- **Linked cards are grouped on the board.** Cards linked to each other, directly or through other cards, share a color stripe, and hovering one highlights the group. Group members in the same column fold into a stack that you click to open; a closed stack shows the card that needs you. Within a column a card stays in its stack: drag it to another column to move it alone.

## v0.1.17 (2026-12-09)

### New

- **Project sidebar badge for finished unread cards.** Projects with finished cards you haven't opened yet now show a green count badge in the expanded sidebar and a bottom-right green dot on the collapsed project rail tile (without covering the red needs-you dot).

## v0.1.16 (2026-12-09)

### Fixes

- **Upgrading Muster now restarts `musterd` automatically.** `musterd` records its version in `daemon.json`, and when `Muster.app` launches against an older daemon (including releases before `0.1.16`), it gracefully stops the old `musterd` (`SIGTERM`, leaving all tmux sessions running) and starts the new one. `muster doctor` also reports the running daemon's version.

## v0.1.15 (2026-12-09)

### Fixes

- **Antigravity cards finish and notify when the executor stops on an API error.** When Antigravity aborts a turn with an error (such as HTTP 404 `NOT_FOUND`), it records the error step in its conversation SQLite database without writing to `transcript.jsonl`. Muster now checks the conversation database (read-only) when a card goes quiet, transitions the card from **Running** to **Done**, and sends a desktop notification so you can continue.

## v0.1.14 (2026-12-09)

### New

- **Rename with AI for Antigravity and Pi.** **Rename with AI** (in a card's title bar and right-click menu) now works on Antigravity and Pi cards too, running a one-shot print prompt with an excerpt of the conversation using the card's active model.
- **Antigravity cards say when a question is waiting.** When Antigravity asks you a question, its card changes to **Needs you**. Open the card and answer in its terminal; the card then goes back to Running. Pressing Escape to cancel the question sets the card to Idle.
  - If the question shows but Antigravity stays on "Waiting..." with nothing to pick, another app's hook is the likely cause. With `agy` 1.5.27, a `PreToolUse` hook in `~/.gemini/config/hooks.json` that answers `ask` for every tool stops the question picker from opening. Remove that entry and restart the card's session.

## v0.1.13 (2026-12-08)

### New

- **Antigravity cards show model, context usage, chat and turn status.** Muster now discovers each Antigravity conversation from its local summary database (with `history.jsonl` fallback), tails its `transcript.jsonl` for the active model, token count, Running/Done turn status and Chat messages, and enables Resume (`agy --conversation <id>`).
- **Pi cards show model, context progress bar, chat and turn status.** Muster now tails Pi's session log under `~/.pi/agent/sessions` for `model_change`, per-response token usage (with the model's `contextWindow` read from `~/.pi/agent/models-store.json` for a real percentage bar), Running/Done status and Chat messages.

### Fixes

- Log-driven cards (Codex, Antigravity, Pi) started without an initial prompt — or restored across a daemon restart — now lazily discover their session log as soon as the first turn runs.
- Handing off a card now updates the project's remembered "last used" agent in the new-card picker.

## v0.1.12 (2026-12-08)

### New

- **Hand off to another agent from inside a card.** The **Hand off** button in a card's details column is now a split button: click **Hand off** to continue with the same agent as before, or click the arrow next to it to choose another installed agent (such as Antigravity, Codex or Cursor).

## v0.1.11 (2026-12-07)

### Fixes

- Shift+Enter in a Pi card submitted the prompt. It now adds a new line, as in the other agents' cards.

## v0.1.10 (2026-12-06)

### New

- **Choose the agent's model.** `muster card new` and `muster spawn` take `--model <id>`, so a card or a subtask can run on a model other than the agent's default. Muster passes it to the agent's own model option: Claude Code, Cursor, Antigravity, Pi and Copilot get `--model`; Codex, Gemini CLI and Qwen Code get `-m`. The model shows on the card, in its details, in `muster context list` and in `muster context read --summary`. Without `--model`, nothing changes.
- opencode, Grok and the shell have no model option and refuse `--model` with an error that says so. For a chosen OpenRouter model, use Pi instead: `--agent pi --model openrouter/<model>`.

### Fixes

- A spawned agent sometimes wrote the command to report back in its reply instead of running it, so the parent card never got the result. The instructions now say plainly to run it.

## v0.1.9 (2026-12-05)

### New

- **Remote access without Tailscale.** Settings → Remote access now lets you choose how devices reach Muster: through Tailscale as before, straight over your local network on a port you pick (plain HTTP, for a network you trust), or through your own reverse proxy or tunnel, such as Caddy, nginx or a Cloudflare Tunnel, at an address you enter. Pairing works the same way in all three. The ports can be changed too, including the one on your tailnet (443 gives an address without a port).

## v0.1.8 (2026-12-04)

### New

- **Full-screen cards.** The new button next to Close in a card's title bar, or ⇧⌘↵, makes the card fill the whole window instead of floating over the board; with Muster in full screen, the card fills the screen. Press it again to go back. Muster remembers the choice for the next card.
- **New-version note.** Once a day the app asks GitHub for the latest release. When a newer one is out, a small mark appears above the Settings gear; clicking it shows how to upgrade, with Homebrew or by download, and lets you skip that version. No popups. Turn the check off in Settings → About.
- **GitHub link in Settings**, at the end of About.
- **`muster version`** (also `--version`) prints the CLI's version and the commit it was built from. Running `muster` with no command shows it above the usage, and `muster doctor` now includes the commit.

## v0.1.7 (2026-12-03)

### New

- **Delete from the card's right-click menu.** It asks first, as the Delete button inside the card does.

### Fixes

- `muster doctor`, the daemon and Settings > About reported 0.1.0 in every build. They now report the release's version.
- When an agent exited with an error, for example because its CLI needed an update, the card only said the session ended, and what the agent printed was lost unless the card was open at the time. The card now shows the exit code and the last line printed. Open it to see the end of the output, with **Copy output**. Starting the card again clears it.
- Text selected in a card's terminal could not be copied: a drag selected it in tmux, which kept it to itself. Letting go of a drag now puts the text on the clipboard. Programs in cards still cannot set the clipboard unless you allow it in Settings. Before, that setting did not work either. ⌘C also copies an Option-drag selection.

## v0.1.6 (2026-12-03)

### New

- **Qwen Code and Pi.** Both are in the agent picker when their commands (`qwen`, `pi`) are installed. Muster starts them with a prompt and a session id it chooses, so a card can be resumed after you exit the agent, after Muster stops it for sitting idle, or after a restart. Their status comes from terminal activity, as for Gemini. `muster doctor` lists them, and `muster spawn --agent qwen` or `--agent pi` hands them subtasks.

### Fixes

- Opening a file link with a range of lines, such as `app/views/page.html.erb:114-116`, highlighted only the first line in the file viewer. The viewer now highlights the whole range, shows it in its header and copies it with **Copy path**. `#L114-L116` and `(lines 114-116)` work too.

### Docs

- `docs/AGENTS.md` lists the files to change when adding another agent CLI.

## v0.1.5 (2026-11-29)

### New

- **Agents can hand subtasks to other agents.** From inside a card, `muster spawn "task" --agent cursor` starts a new card, linked to the caller, that works on the task with any supported agent (Claude Code, Cursor, Codex, opencode, Gemini). When it is done, it sends its result back to the card that started it. `--worktree BRANCH` gives the new card its own worktree; `--title` names it. Spawns and handoffs together are limited to 3 new cards per card every 10 minutes.
- **`muster doctor`** prints a report for bug reports: macOS, Muster, tmux and agent versions, the daemon and its tmux server's setup, and the end of the daemon log. It lists the problems it finds with how to fix each one, such as a daemon left running from before an update or a tmux server without Muster's configuration. It changes nothing, holds no tokens and shows your home folder as `~`. Run `muster doctor | pbcopy` in Terminal (or `/Applications/Muster.app/Contents/MacOS/muster doctor | pbcopy` if you did not install with Homebrew) and paste it into your issue.

### Fixes

- On a phone or tablet, swiping up or down on a card's terminal did nothing, so you could not scroll back through its output. A swipe now scrolls the terminal, and a flick keeps it gliding for a moment. In a full-screen program that takes mouse input, such as an agent, the swipe scrolls that program instead. Tapping still brings up the keyboard.

## v0.1.4 (2026-11-27)

### New

- **Sort a column by when its cards last ran.** From a column's menu, **Sort by last ran** reorders its cards once. **Keep sorted by last ran** keeps the column in that order as cards start running, and the column header shows a sort icon while it is on.

### Fixes

- When an agent asked several questions at once, the questions panel in the card grew past the bottom of the window and could not be scrolled. The last questions and the **Send answers** button were out of reach. The panel now scrolls and leaves room for the terminal.

## v0.1.3 (2026-11-26)

### New

- **Linux packages** for Debian 13 and Ubuntu 24.04 or newer, on `amd64` and `arm64`. Shortcuts use Ctrl instead of ⌘, closing the window quits the app (sessions keep running), and there is no notch strip.

The macOS app had no changes.

## v0.1.2 (2026-11-20)

### New

- **File viewer.** ⌘-click a file an agent names in the terminal, or click it in the Chat tab, to see it at that line with syntax colours and ⌘F to find.
- **Open in your editor** (⌘O) at the same line, plus **Reveal in Finder** and **Copy path**. Choose the editor in Settings → Files.
- Only files in the card's folder and project open, unless you allow any file in Settings → Files.

### Fixes

- A file path an agent wrapped onto an indented next line is joined back into one link.
- Names without an extension, such as `Guardfile` or `bin/rails:12`, count as file paths.

## v0.1.1 (2026-11-18)

The first public build: a macOS app that runs coding-agent CLIs as cards on a kanban board, with answers to agent questions and permission requests on the card, a Changes tab for reviewing diffs, a tracker, idle sessions that sleep and resume, and phone or tablet access over your own Tailscale network.
