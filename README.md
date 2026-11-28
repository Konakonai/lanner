# Lanner

English | [简体中文](README.zh-CN.md)

See what your AI coding agents' work is worth, how fast they answer, and how much of your plan
limits is left.

Lanner is a GTK 4 and libadwaita app for Linux. It reads the logs that coding agents keep on your
computer and shows where the tokens go and what they would cost at API prices: by day, by model,
by project and by request. It updates live while the agents work.

![Today's cost, requests and sessions](data/screenshots/today.png)

<table>
  <tr>
    <td><img src="data/screenshots/history.png" alt="Usage over time, by agent" /></td>
    <td><img src="data/screenshots/models.png" alt="Speed and cost of each model" /></td>
    <td><img src="data/screenshots/session.png" alt="One session, request by request" /></td>
  </tr>
  <tr>
    <td align="center"><sub>History &amp; heatmap</sub></td>
    <td align="center"><sub>Model speed &amp; cost</sub></td>
    <td align="center"><sub>Session breakdown</sub></td>
  </tr>
</table>

## Features

- **Today**: API value, requests, tokens and cache hit rate, a timeline of every session, and the
  models you used.
- **History**: daily or weekly totals by agent, a year heatmap, streaks, and the projects and
  models with the highest API value.
- **Models**: time to first token and output tokens per second, as distributions you can compare.
- **Sessions**: search every session, then open one to see each request, how much of its context
  came from the cache, and the running total. Subagent conversations fold into their parent.
- **Rate limits**: how much of each limit window is used and when it resets. Codex writes its
  limits to its logs, which only change while it runs on your computer, so Lanner shows how old
  they are. Turn on **Check limits online** in Preferences to get Claude and Codex limits straight
  from Anthropic and OpenAI, including use from other devices.
- **Plans**: Lanner reads which Claude and Codex plan you are on and suggests list prices for the
  plans of every agent. Set what you pay in Preferences, and History shows how many times its price
  the work on your plans was worth.
- **Prices**: from [models.dev](https://models.dev) with [OpenRouter](https://openrouter.ai) filling
  gaps, including the 5-minute and one-hour cache write rates. Models without a price can be
  mapped to one that has a price, or given a price of their own.
- **Terminal**: `lanner report` and `lanner status` print the same numbers, as text or JSON.
- **Languages**: English and Simplified Chinese, switchable in Preferences. See [Translating](#translating) to add yours.

## API value

Lanner prices every request at the provider's API rates, cache reads and writes included. That
is the bill if you use an agent with an API key. On a subscription you pay a flat price instead,
so read it as what your work would have cost through the API, not what you paid.

## Supported agents

| Agent | Logs read | Moved by |
| --- | --- | --- |
| Claude Code | `~/.config/claude/projects`, `~/.claude/projects`, and Claude Desktop's local agent sessions | `CLAUDE_CONFIG_DIR` |
| Codex | `~/.codex/sessions` and `~/.codex/archived_sessions`, compressed rollouts included | `CODEX_HOME` |
| Antigravity | `~/.gemini/antigravity*/conversations` and `~/.config/antigravity/conversations` | `ANTIGRAVITY_DATA_DIR` |
| Grok Build | `~/.grok/sessions` | `GROK_HOME` |
| Pi | `~/.pi/agent/sessions` | `PI_CODING_AGENT_DIR` |

The variables are the ones the agents read themselves, except `ANTIGRAVITY_DATA_DIR`. Each can list
several directories separated by commas.

Requests that appear in more than one file, such as resumed or forked sessions and archived
copies, are counted once.

## Privacy

Lanner only reads. Your logs never leave your computer. By default the only network requests
download the public price lists from models.dev and OpenRouter, once a day or when you ask.

**Check limits online** is off until you turn it on in Preferences. Then Lanner reads the sign-in
that the `claude` and `codex` commands saved on your computer and sends it to Anthropic and
OpenAI, the companies that issued it, to ask how much of your plan limits is used: every five
minutes while the app is open, and when `lanner report` or `lanner status` runs more than five
minutes after the last check. Lanner never stores, renews or sends the sign-in anywhere else. If it
has expired, Lanner says since when and leaves it for the agent to renew the next time it runs.
Claude Code inside Claude Desktop keeps its sign-in in the app, out of Lanner's reach, so Claude
limits need the `claude` command signed in. The last answer, without the sign-in, is kept in
`~/.cache/lanner/limits.json`.

To tell which plan you are on, Lanner reads the plan fields of Claude Code's `~/.claude.json` and
the plan type Codex reports with its limits. Your choices in Preferences are saved in
`~/.config/lanner/settings.toml`.

Parsed logs are cached in `~/.cache/lanner`, so later starts only read what changed.

## Install

### Flatpak (any Linux distro)

Download `lanner-x86_64.flatpak` from the [latest release](https://github.com/Konakonai/lanner/releases/latest)
and install it:

```sh
flatpak remote-add --user --if-not-exists flathub https://dl.flathub.org/repo/flathub.flatpakrepo
flatpak install --user lanner-x86_64.flatpak
```

The Flatpak sandbox only requests read-only access to the default agent log directories. If you
moved an agent's logs with an environment variable, grant read-only access to that path too:

```sh
flatpak override --user --filesystem=/path/to/logs:ro io.github.konakonai.Lanner
```

### Nix

```sh
nix run github:Konakonai/lanner
```

In a flake-based NixOS or Home Manager configuration, add the input and install
`inputs.lanner.packages.${pkgs.stdenv.hostPlatform.system}.default`.

### Arch Linux

A ready-to-build `PKGBUILD` lives in [`packaging/aur/`](packaging/aur/PKGBUILD):

```sh
cd packaging/aur && makepkg -si
```

### From source

You need a recent stable Rust toolchain, pkg-config, and the development files for GTK 4.18 or
newer, libadwaita 1.8 or newer, and SQLite.

```sh
cargo build --release
install -Dm755 target/release/lanner -t ~/.local/bin
install -Dm644 data/io.github.konakonai.Lanner.desktop -t ~/.local/share/applications
install -Dm644 data/io.github.konakonai.Lanner.svg -t ~/.local/share/icons/hicolor/scalable/apps
```

## Terminal use

```sh
lanner report                        # today, by agent, with plan and limit summaries
lanner report -r 30d -b project      # ranges: today, yesterday, 7d, 30d, 90d, all
lanner report -r 7d -b model --json  # groups: agent, model, project, session
lanner status                        # one line of JSON for status bars
lanner prices                        # download fresh prices
```

## Prices

Models without a price count as $0 and are listed on a banner. Open **Prices** from the main menu
to map such a model to one with a price, for example `gemini-3-pro-preview`. Mappings and your own
prices live in `~/.config/lanner/prices.toml`:

```toml
[alias]
"gemini-pro-default" = "gemini-3-pro-preview"

# US dollars per million tokens.
[model."my-local-model"]
input = 0.0
output = 0.0
cache_read = 0.0
cache_write = 0.0
```

## Translating

Translations are gettext PO files in [`po/`](po), compiled into the binary when it is built. To
add a language, copy `po/lanner.pot` to `po/<language>.po` (for example `de.po` or `pt_BR.po`),
translate it with any PO editor, and open a pull request. After changing strings in the code,
`po/update.sh` refreshes the template and merges it into every translation; it needs GNU gettext
1.0 or newer. The command line stays in English, since scripts read its output.

## Development

```sh
nix develop
cargo run
cargo test
```

Tests run the parsers on made-up logs in `tests/fixtures`. To try the app without real logs, or to
take screenshots, `tools/demo-home.py` writes a home directory of made-up sessions:

```sh
python3 tools/demo-home.py /tmp/lanner-demo --online-limits
HOME=/tmp/lanner-demo XDG_CACHE_HOME=/tmp/lanner-demo/.cache XDG_CONFIG_HOME=/tmp/lanner-demo/.config cargo run
```

`LANG=zh_CN.UTF-8` shows the app in Chinese.

## Community

- [LINUX DO](https://linux.do) — Linux and developer community.

## License

GPL-3.0-or-later. See [LICENSE](LICENSE).

Lanner is not affiliated with Anthropic, OpenAI, Google or xAI. Product names belong to their
owners.
