# Troubleshooting

## Reporting a problem

Run this in Terminal (not inside a card) and paste the result into your report:

```sh
/Applications/Muster.app/Contents/MacOS/muster doctor | pbcopy
```

It lists your macOS, Muster, tmux and agent versions, how Muster's tmux server is
set up (mouse, wheel keys, each session's mouse state) and the end of the daemon
log. Under **Findings** it lists known problems, each with the command or steps that
fix it; try those first. **Notes** are worth knowing but not problems by themselves.
It changes nothing. It holds no
tokens and shows your home folder as `~`, but read it before sharing: the log can
mention card ids and folder names.

On Windows, in PowerShell:

```powershell
& "$env:LOCALAPPDATA\Muster\muster.exe" doctor | Set-Clipboard
```

To restart the daemon on Windows, where these pages say `pkill -x musterd`, run
`& "$env:LOCALAPPDATA\Muster\musterd.exe" stop`. Sessions survive.

## Scrolling does not work in a card

Run `muster doctor` (above) and look at its Findings. Common causes:

- **Mouse support is off on Muster's tmux server.** The server was started by an
  older Muster and kept running through updates. Load the current configuration
  into it; sessions keep running:
  `tmux -L muster source-file ~/Library/Application\ Support/Muster/tmux.conf`
- **A program asked for the mouse.** tmux then passes the wheel to that program
  instead of scrolling. Claude Code's full-screen view scrolls itself; update the
  agent if it does not.
- **tmux is older than 3.2.** Run `brew upgrade tmux`.

## The app shows an old behaviour after an update

The window is new but the daemon is still the old one. Quit Muster, run
`pkill -x musterd`, open Muster again. Sessions survive.

Check which daemon is running:

```sh
pgrep -fl musterd
```

There should be one for stable (inside `/Applications/Muster.app`) and, while
developing, one from `target/debug`.

## Prompt arrows or borders show as `_` or `-`

An old daemon without UTF-8 mode is running. Restart the daemon as above.

## A second Muster appears in Spotlight

A built copy was left in a build folder. `scripts/install-stable.sh` moves the built
app instead of copying it, and the build folders are marked as not indexed. Move any
stray `Muster.app` to the Trash.

## "tmux is not installed"

`brew install tmux`, then restart the daemon. `MUSTER_TMUX` can point at a specific
binary.

## Hooks do not arrive (status never changes)

The hook socket path must be shorter than 104 bytes. Keep `MUSTER_HOME` short. The
daemon reports this as a notice in the app.

## A card says the session was interrupted

The Mac restarted or the tmux server stopped. Use Restore on the card: it replays the
saved scrollback and resumes the agent's conversation.

## Resuming by session id fails

The card's Folder must be the folder the session was created in, and the session
must not be open somewhere else at the same time.

## Logs

- Daemon: `$MUSTER_HOME/musterd.log`
- Dev daemon: `~/.muster-dev/musterd.log`

## Starting clean in dev

Stop Muster Dev, then move `~/.muster-dev` to the Trash. Stable is not affected.

## Which build am I running?

Settings → About shows the git commit the app was built from, and the same for the
daemon. The two are separate programs: after an update the daemon keeps
running the old build until it is restarted, and About says so when the commits differ.
To restart it, quit Muster, run `pkill -x musterd`, and open Muster again; sessions keep
running. `musterd --version` prints the daemon's commit too, and `muster version` the CLI's.
