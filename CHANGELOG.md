# Changelog

## 0.1.0 (2026-11-27)

First release.

- Today, History, Models and Sessions views, with live updates while agents work.
- Claude Code, Codex, Antigravity, Grok Build and Pi logs, with requests deduplicated across
  resumed, forked and archived sessions.
- Log locations follow `CLAUDE_CONFIG_DIR`, `CODEX_HOME`, `ANTIGRAVITY_DATA_DIR`, `GROK_HOME` and
  `PI_CODING_AGENT_DIR`.
- Prices from models.dev and OpenRouter, including one-hour cache writes, with aliases and
  overrides in `~/.config/lanner/prices.toml`.
- Time to first token and output speed per model; Codex rate-limit windows.
- `lanner report` and `lanner status` for the terminal.
