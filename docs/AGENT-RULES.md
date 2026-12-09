# Rules for agents working on Muster

Loaded by coding agents in every session (`AGENTS.md` and `CLAUDE.md` in the repo root link here), so
keep it short. How Muster integrates with each agent CLI is in `docs/AGENTS.md`; read it
before changing or debugging an integration.

## Debugging

- Reproduce the problem before explaining it. Say what you ran and what you saw.
- Before blaming another tool, reproduce the problem without Muster. Then change one
  thing at a time until it goes away.
- Never say "nothing is intercepting this" without checking: global and project config,
  hooks, plugins, environment variables.
- If it broke after an update, read that version's whole changelog and compare each
  entry with the local setup.
- Label each claim as verified (with the command) or a guess.
- If the user says it's still broken, treat your explanation as wrong and test again.
- Don't call it fixed until the user's original steps work.
