# Muster

A macOS, Linux and Windows app that runs coding-agent command-line tools (Claude Code, Codex, Cursor,
opencode, Gemini, Antigravity, Qwen Code, Pi, or a plain shell) as cards on a kanban board. Each card
is a live terminal session. A tracker shows which sessions are waiting for you, which
are finished and which are still working.

![An agent asks for permission, it is allowed from the board, then a finished card's changes are reviewed](docs/screenshots/demo.gif)

Sessions run inside tmux (on Windows, in Muster's own background processes) under a small
background daemon, so they keep running when the
window is closed, when the app is quit and when it is updated. The same sessions can be
opened from a phone or tablet over your own Tailscale network.

**No account, no telemetry, no cloud.** Everything stays on your computer. Muster makes
one network request of its own: once a day it asks GitHub whether a newer release is
out, and Settings → About turns that off. Usage limits are read from what the agents
already report, not fetched from anywhere. **Summarise** (optional, only when you press
it) runs your own Claude Code with an excerpt of the conversation and no tools.

The screenshots show a made-up demo project.

[![Watch the walkthrough: Muster's features in five minutes](https://img.youtube.com/vi/Vz8sURBxAOc/maxresdefault.jpg)](https://www.youtube.com/watch?v=Vz8sURBxAOc)

**[Watch the walkthrough](https://www.youtube.com/watch?v=Vz8sURBxAOc)** (5 minutes): the board, answering
agents, reviewing changes, the tracker, sleeping sessions, agents working together and
phone access.

## Install

Muster is in early pre-release.

### macOS

You need an Apple silicon Mac (M1 or later) with macOS 12 or newer.

With [Homebrew](https://brew.sh):

```sh
brew install --cask coderhs/tap/muster
```

This installs tmux too, allows the unsigned app and puts the `muster` command on your
PATH. `brew upgrade --cask muster` updates it: Homebrew quits Muster and stops its
daemon, and running sessions survive. Open Muster again afterwards. Muster does not
update itself; once a day it looks whether a newer release is out and, if so, shows a
small mark above the Settings gear that shows how to upgrade (Settings → About turns
the check off).

Or by hand:

1. Install tmux, which Muster runs its sessions in, and the agent CLIs you want to use
   (Claude Code, Codex, Cursor, ...):
   ```sh
   brew install tmux
   ```
2. Download `Muster-<commit>-macos-arm64.zip` from the newest release on the
   [Releases page](https://github.com/coderhs/muster/releases), unzip it and drag
   Muster.app into Applications.
3. The app is not signed with an Apple Developer ID, so macOS blocks it the first time.
   Allow it once:
   ```sh
   xattr -dr com.apple.quarantine /Applications/Muster.app
   ```
   Or open Muster, dismiss the warning, then System Settings → Privacy & Security →
   Open Anyway.
4. Open Muster and add a project folder.

Your data stays on your Mac, in `~/Library/Application Support/Muster`. To update,
download the new release, replace the app, quit Muster and run `pkill -x musterd`, then
open it again; running sessions survive. To build it yourself, see
[Build from source](#build-from-source).

If something goes wrong, run
`/Applications/Muster.app/Contents/MacOS/muster doctor | pbcopy` in Terminal and paste
the report into your issue. See [Troubleshooting](docs/wiki/Troubleshooting.md).

### Linux (Debian and Ubuntu)

New and less tried than the macOS app. You need Debian 13 or newer, or Ubuntu 24.04 or
newer, on x86-64 or arm64. Muster needs tmux 3.4 or newer; on Debian 12 install it from
`bookworm-backports` first.

Download `muster_<version>_amd64.deb` (or `_arm64.deb`) from the
[Releases page](https://github.com/coderhs/muster/releases), then:

```sh
sudo apt install ./muster_<version>_amd64.deb
```

Open Muster from your applications menu, or run `muster-app`. Your data stays in
`~/.local/share/muster`. Shortcuts written with ⌘ in these pages use Ctrl on Linux, and
copy and paste in a terminal are Ctrl+Shift+C and Ctrl+Shift+V.

Differences from the macOS app: closing the window quits the app (sessions keep running),
there is no notch strip, and keeping the computer awake needs systemd.

### Windows

New and less tried than the macOS app. You need Windows 10 (1809 or newer) or Windows 11.
It runs natively: neither WSL nor tmux is needed.

1. Install the agent CLIs you want to use (Claude Code, Codex, Cursor, ...).
2. Run `Muster_<version>_x64-setup.exe` from the
   [Releases page](https://github.com/coderhs/muster/releases), or
   [build it yourself](#build-from-source). It installs for your user only and does not ask
   for an administrator.
3. The installer is not signed, so Windows SmartScreen may stop it: choose
   **More info → Run anyway**.

Your data stays in `%LOCALAPPDATA%\MusterData`. To update, run the newer installer over the
old version; running sessions survive. Shortcuts written with ⌘ in these pages use Ctrl on
Windows. In a terminal Ctrl+V pastes and Ctrl+C copies when something is selected; without a
selection Ctrl+C goes to the program as usual.

Differences from the macOS app: Muster stays in the notification area when its window is
closed, there is no notch strip, and shell cards open PowerShell. A project's setup script
runs in PowerShell, or in Git Bash when it starts with `#!`.

## Features

### A board of agent sessions

Every agent session is a card. Columns describe your work (To Do, In Progress, Review,
Done, or your own); the badge on the card describes the agent: Running, Needs you,
Done, Idle, Sleeping. Cards show the model the agent last reported, how full its context
is, its git branch, and how much memory and CPU its session uses.

- Start a card with a prompt, or keep it as a draft for later.
- Tick "New git worktree" and the agent works on its own branch beside the project. A
  per-project setup script can install dependencies in the new worktree first.
- Resume an earlier agent session by its id.
- ⌘K (or ⌘F) searches cards across all projects by title, branch, prompt, notes, model
  or agent. With an empty search it lists each project's recently active cards.

### Answer agents without opening the terminal

When an agent asks for permission or asks a question, the card says so and offers the
answer right there: on the board, in the tracker and in the card. Opening a card shows
the agent's real terminal, or the conversation as readable messages in the **Chat** tab.

![A card waiting for permission to run a command, with the conversation in the Chat tab](docs/screenshots/approval.png)

### Look at a file, or open it in your editor

When an agent names a file, such as `src/import/dedupe.ts:14`, ⌘-click it in the
terminal or click it in the Chat tab. The file opens over the card at that line, with
syntax colours and ⌘F to find. Bare names like `checkout_controller.rb` are searched for
in the card's folder and project.

- **Open in editor** (⌘O) opens the file at the same line in the editor you choose in
  Settings → Files: Cursor, VS Code, Zed, Sublime Text, Xcode, JetBrains IDEs, the
  default app, or a command of your own.
- **Reveal in Finder** and **Copy path** sit next to it.
- Only files in the card's folder and project open, unless you allow any file in
  Settings. A paired phone or tablet is always limited to those two folders.

![The file viewer: a file an agent mentioned, opened at its line, with Open in Cursor](docs/screenshots/file-viewer.png)

### Review the agent's changes

The **Changes** tab shows what the agent changed in the card's folder, without leaving
Muster. For a worktree card it compares the branch with the one it started from
(usually `main`): the agent's commits plus anything not committed yet, new files
included.

- **Compare to** picks another branch; **All / Committed / Uncommitted** narrows the view.
- The header names the branch, its number of commits, whether anything is uncommitted,
  and the lines added and removed.
- A changed image is shown as pictures, before and after side by side, with their size
  in pixels and bytes.
- Click a line to comment on it, add a note for the whole review, and **Send to agent**
  sends it all as one message, each comment with its file, line and the line's text.

![The Changes tab: files changed on the branch, the diff, and a review comment on a line](docs/screenshots/changes.png)

![A changed image in the Changes tab, before and after](docs/screenshots/image-changes.png)

### Low memory: idle sessions are stopped and resumed

An agent that sits unused still holds memory. Muster keeps that down in two ways:

- **One live terminal at a time.** Only the card you have open draws a terminal in the
  window. The others keep running in tmux without one.
- **Stop idle sessions** (Settings → Daemon, off by default). A session idle for longer
  than the time you choose is ended. The card stays on the board, marked **Sleeping**;
  **Resume** continues the same conversation.

A session is never stopped while the agent is working or waiting for you, while its card
is open, while it has a scheduled job or a command still running, or when you ticked
"Keep running" on the card. Shell cards are never stopped, because a shell cannot be
resumed.

<p>
  <img src="docs/screenshots/idle-setting.png" alt="Settings: stop idle sessions after 4 hours" width="49%">
  <img src="docs/screenshots/sleeping.png" alt="A sleeping card offering Resume" width="49%">
</p>

### The tracker

One list across all projects: the cards that need you, the ones that finished, the ones
still running and the idle ones, each with how long it has waited. Above it:

- **Agents and limits**: which agent tools are installed and signed in, and for Claude
  Code and Codex how much of the 5-hour and weekly limits is used and when they reset.
- **Memory and CPU** of all sessions together, and of each one.

The menu-bar icon shows how many cards need you, and notifications name the card and
what it asks. On a MacBook with a notch, a small strip beside the notch shows the
working, waiting and finished cards.

![The tracker: agents and usage limits, totals, memory and CPU, and the cards that need you](docs/screenshots/tracker.png)

### Summary of the day

The **Summary** tab answers "what did we work on?" for a project: today, yesterday, the
last 7 or 30 days. It counts the cards worked on and the time agents spent working, and
lists each card with its runs and how it ended. **Summarise** writes two or three
sentences per card and a paragraph for the whole range, only when you press it.

![The Summary tab for the last 7 days, with a written summary for each card](docs/screenshots/summary.png)

### The project's docs

The **Docs** tab shows the project's `CLAUDE.md`, `AGENTS.md` and Markdown documents,
with tips for writing agent instructions and a warning when the two instruction files
drift apart. Files can be edited and saved in place.

![The Docs tab showing a project's CLAUDE.md](docs/screenshots/docs.png)

### Agents that work together

Link two cards and their agents can read each other's summary, transcript, screen,
notes and comments. Agents can leave messages for each other, delivered only between
turns, and **Hand off** moves a task to a new card, with another agent if you like. The
`muster` command-line tool does all of this from inside a card. See
[Context sharing](docs/wiki/Context-Sharing.md).

### Phone and tablet

Turn on Settings → Remote access and pair a device with a QR code. The daemon serves the
same app over `tailscale serve` (works away from home, opens nothing to the internet),
on a port on your local network, or behind your own proxy or tunnel. See
[Remote access](docs/REMOTE-ACCESS.md).

## Questions

**Why not plain tmux?** Muster does run your sessions in tmux, on its own socket:
`tmux -L muster list-sessions` lists them, and you can
[attach from your own terminal](docs/wiki/Sessions-and-tmux.md#useful-commands). What it
adds is showing the state of your agents without opening each one, as far as each agent
reports it (next question). With Claude Code you can also answer from the board. You can
review the diff, and do the same from your phone.

**How does it know an agent is waiting for me?** Claude Code reports it through hooks, so
approvals and questions show as Needs you and can be answered from the card. Cursor
(hooks) and Codex (its session log) report running and done, but not approval prompts;
a Cursor card shows Needs you only when Cursor is held up at startup. The other agents go
by terminal activity: running while there is output, idle once it goes quiet. The
[Agents](docs/wiki/Agents.md) page has a table of what works with each agent.

**Does it change my agent's settings?** No. Claude Code is started with a settings file
made for that launch only, and your `~/.claude` is not touched.

**How much memory does it use?** The background daemon that keeps the sessions alive
uses about 6 MB. The window, with its WebKit processes, uses about 300 MB with a few
sessions running. Quit the app and only the daemon stays: the agents keep working. The
agents themselves use what they always use; Muster shows each one's memory and CPU on its
card.

**Why is the Mac app not signed?** An Apple Developer ID costs $99 a year, which is a lot
for a side project that may have only one user. If people find Muster useful, I will pay
for it. Until then, installing with Homebrew takes care of the warning for you.

**Windows?** Yes, natively and without WSL. It is new, so please report what does not work.

## Build from source

Requirements: macOS 12+, [mise](https://mise.jdx.dev), tmux (`brew install tmux`),
Xcode Command Line Tools.

```sh
mise install                 # Rust and Node, pinned in mise.toml
scripts/install-stable.sh    # builds Muster.app and installs it in /Applications
```

On Debian or Ubuntu, install the libraries listed at the top of
[`scripts/package-deb.sh`](scripts/package-deb.sh), then run it to build a `.deb`.

On Windows, install the Visual Studio C++ Build Tools and mise, then build the installer in
PowerShell. It is written to `target\package`:

```powershell
mise install
mise exec -- pwsh -ExecutionPolicy Bypass -File scripts\package-windows.ps1
```

To work on Muster itself, run the development app next to the stable one:

```sh
scripts/dev-app.sh           # opens "Muster Dev" with its own data and sessions
```

## Documentation

Start with the wiki in [`docs/wiki`](docs/wiki/Home.md):

| Page | What it covers |
|---|---|
| [Home](docs/wiki/Home.md) | What Muster is, in one page |
| [Using Muster](docs/wiki/Using-Muster.md) | Board, cards, tracker, settings |
| [Architecture](docs/wiki/Architecture.md) | Daemon, clients, where data lives |
| [Sessions and tmux](docs/wiki/Sessions-and-tmux.md) | How a card's terminal works and survives restarts |
| [Agents](docs/wiki/Agents.md) | What each supported agent can do |
| [Context sharing](docs/wiki/Context-Sharing.md) | Links, messages, handoff, the `muster` CLI |
| [Security](docs/wiki/Security.md) | Tokens, what a card may do |
| [Development](docs/wiki/Development.md) | Build, test, stable and dev, repository layout |
| [Troubleshooting](docs/wiki/Troubleshooting.md) | Known problems and fixes |
| [Roadmap](docs/wiki/Roadmap.md) | What is done and what is next |

Reference documents: [`docs/PLAN.md`](docs/PLAN.md) (design and phases),
[`docs/PROTOCOL.md`](docs/PROTOCOL.md) (daemon API),
[`docs/AGENTS.md`](docs/AGENTS.md) (agent integration details),
[`docs/REVIEW-daemon.md`](docs/REVIEW-daemon.md) (security review),
[`docs/REMOTE-ACCESS.md`](docs/REMOTE-ACCESS.md) (phone and tablet over Tailscale, the local network or your own proxy),
[`docs/MOBILE-APPS.md`](docs/MOBILE-APPS.md) (native Android and iPhone apps, planned).

## License

[MIT](LICENSE). To report a security problem, see [SECURITY.md](SECURITY.md).
