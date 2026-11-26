# Lanner

See what your AI coding agents cost and how fast they answer.

Lanner is a GTK 4 and libadwaita app for Linux. It reads the logs that coding agents keep on your
computer and shows where the tokens and the money go: by day, by model, by project and by request.
It updates live while the agents work.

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

- **Today**: cost, requests, tokens and cache hit rate, a timeline of every session, and the
  models you used.
- **History**: daily or weekly totals by agent, a year heatmap, streaks, and the projects and
  models that cost the most.
- **Models**: time to first token and output tokens per second, as distributions you can compare.
- **Sessions**: search every session, then open one to see each request, how much of its context
  came from the cache, and the running cost. Subagent conversations fold into their parent.
- **Rate limits**: Codex's 5-hour and weekly windows, with how much of each has been used and
  when it resets.
- **Prices**: from [models.dev](https://models.dev) with [OpenRouter](https://openrouter.ai) filling
  gaps, including the 5-minute and one-hour cache write rates. Models without a price can be
  mapped to one that has a price, or given a price of their own.
- **Terminal**: `lanner report` and `lanner status` print the same numbers, as text or JSON.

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

Lanner only reads. Your logs never leave your computer. The only network requests download the
public price lists from models.dev and OpenRouter, once a day or when you ask.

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
lanner report                        # today, by agent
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

## Development

```sh
nix develop
cargo run
cargo test
```

Tests run the parsers on made-up logs in `tests/fixtures`. To try the app without real logs, or to
take screenshots, `tools/demo-home.py` writes a home directory of made-up sessions:

```sh
python3 tools/demo-home.py /tmp/lanner-demo
HOME=/tmp/lanner-demo XDG_CACHE_HOME=/tmp/lanner-demo/.cache XDG_CONFIG_HOME=/tmp/lanner-demo/.config cargo run
```

## License

GPL-3.0-or-later. See [LICENSE](LICENSE).

Lanner is not affiliated with Anthropic, OpenAI, Google or xAI. Product names belong to their
owners.
