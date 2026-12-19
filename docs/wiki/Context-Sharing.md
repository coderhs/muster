# Context sharing

Agents in different cards can read each other's work and send each other messages,
but only where you allow it.

## Links

Link two cards from the card menu or with `muster link <card> <card>`. A link is the
permission: an agent can read only cards linked to its own.

## Groups on the board

Linked cards, directly or through other cards, form a group and share a color stripe.
Hover a card to highlight its group. Group members in the same column fold into a
stack; click its header to expand it. Within a column a card stays in its stack. Drag it
to another column to move it alone, or unlink it.

To name a group, change its color or delete all its cards, use the pencil on a stack or
**Group…** in a linked card's right-click menu.

## What a linked agent can read

| Kind | Contents |
|---|---|
| Summary | A short recent summary of the other card. |
| Transcript | The last N messages of its conversation. |
| Screen | What its terminal shows right now. |
| Notes | The card's notes. |
| Comments | The card's comments, each with who wrote it. |

## Comments and notes

Every card has a **Comments** tab next to its details. You write there, and so can
agents: the agent in the card, and agents in cards linked to it. Each comment shows
who wrote it — "You", or the agent's name (with its card's title when it came from
another card). Muster fills that in itself; an agent cannot sign as you or as another
agent. A comment from an agent marks the card unread so you notice it.

Agents can also write the card's **notes**. Under the notes, Muster shows who last
edited them and when.

## Messages

`muster send <card> <text>` leaves a message for another agent. It is delivered when
that agent is **between turns**, never in the middle of one, and it is pasted as text,
so it cannot press keys or run commands by itself. Queued messages are visible on the
card and can be cancelled.

## Handoff

From an open card, click **Hand off** to continue the work in a new linked card with
the same agent, or open the dropdown next to it (or **Hand off to** in the card's
right-click menu) to choose another installed agent. From the command line,
`muster handoff <card> [--agent A]` does the same.

## Spawning a card for a subtask

An agent can start another agent on a separate task and get the result back:

```
muster spawn "write tests for the date parser" --agent cursor --worktree tests/date-parser
```

This creates a new card next to the caller's, linked to it, and starts it with the task.
Its prompt tells the agent to report back with `muster send <parent> "..."` when it is
done or stuck. The message reaches the parent between turns, so the parent should end
its turn while it waits.

- `--agent` picks the agent (default: the caller's). `--title` names the card.
- `--model ID` starts the agent with that model (Claude Code, Codex, Cursor, Gemini,
  Antigravity, Qwen Code, GitHub Copilot and Pi). opencode cannot take one; use Pi for
  a chosen OpenRouter model. See [Agents](Agents.md#choosing-a-model). Without it the agent uses its own default, not the caller's model.
- Without `--worktree` the new card works in the caller's folder. Give it work that
  doesn't touch the same files, or a branch of its own: `--worktree BRANCH` creates a
  worktree for it, like `card new --worktree`.
- Spawns count toward the same limit as handoffs: 3 new cards per card per 10 minutes.
- Replies reach a parent only when Muster can tell it is between turns. That works for
  Claude Code and other agents with turn status. For agents without it, messages wait
  in the card's queue.

From a terminal outside any card, pass the parent: `muster spawn "..." --card <card>`.

## The `muster` CLI

For you, in any terminal:

```
muster status
muster doctor                 # report for a bug report
muster project add <path> [--name N]
muster board <project>
muster summary <project> [--since today|yesterday|7d|30d]
muster card new <project> [--agent A] [--model ID] [--title T] [--prompt P]
                          [--cwd DIR] [--worktree BRANCH] [--resume ID] [--start]
muster card move|start|kill|rm <card>
muster attach <card>
muster stats
muster link|unlink <card> <card>
muster handoff <card>
```

For an agent inside a card (the card is taken from `MUSTER_CARD_ID`):

```
muster context list
muster context read <card> [--summary | --transcript N | --screen | --notes | --comments]
muster card move --me <column>
muster notes set|append <text>
muster comment add <text> [--card <card>]
muster comment list [<card>]
muster send <card> <text>
muster spawn <task> [--agent A] [--model ID] [--title T] [--worktree BRANCH]
```

Claude Code cards get a `muster` skill that explains these commands to the agent.
