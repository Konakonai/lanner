# Changelog

## 0.2.1 (2026-12-16)

- Antigravity: each request is counted under the model that actually answered it. Antigravity can
  route a model tier to another variant (Gemini 4 Neon (High) to `gemini-4-neon-b`) and switch
  between them request by request; Lanner used to give a whole conversation the model of its first
  request, which skewed per-model request counts, speed, API value, session model lists and Today.
- Antigravity requests show their effort (high, xhigh) in the session view.
- Logs are read again on the first start after the update, so the corrected numbers cover past
  conversations too.

## 0.2.0 (2026-11-28)

- "Spend" is now "API value": what the tokens would cost at API prices. On a subscription that is
  the value of your usage, not a bill, and the app says so.
- History: the summary always shows API value, tokens, requests and active days; the switch between
  them now only changes the chart, and sits on it. "Highest-value session" is now "Busiest session"
  (ranked by request count).
- Plans: Lanner detects Claude Code and Codex plans and suggests current US list prices for Claude
  (Pro, Max, Ultra, Team), Codex (Go, Plus, Pro 100/200/500, Business), Antigravity (Google AI
  Plus/Pro/Ultra) and Grok (The X Subscription). Set what you pay in the new Preferences dialog
  (Ctrl+,). History and `lanner report` compare the plans' price with the API value of the work
  done on them.
- Rate limits show how old they are. Codex's logged limits can be days behind, so they are marked
  once they are over an hour old.
- New, off by default: check Claude and Codex limits online with the sign-ins the agents saved,
  every five minutes, including use from other devices. Claude limits appear for the first time.
  `lanner report` and `lanner status` use the checks too. An expired sign-in is reported with its
  date and how to renew it. Claude Code inside Claude Desktop keeps its sign-in to itself, so Claude
  limits need the `claude` command.
- A limit window with nothing used says so, instead of counting down to a reset that each check
  pushes back.
- Simplified Chinese translation and live language switcher in Preferences. Token counts use 万 and
  亿, durations are localized, and technical units like tok/s stay as developers write them.
  Translations are compiled into the binary from `po/`.
- `lanner status` quotas include `observed_at`, `online` and `plan`.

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
