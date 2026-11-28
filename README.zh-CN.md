# Lanner

[English](README.md) | 简体中文

查看本地 AI 编程 Agent 的等效 API 价值、响应速度与订阅用量限额。

Lanner 是一款面向 Linux 的 GTK 4 / libadwaita 应用。它直接读取各类编程 Agent 保存在本地的日志，按天、按模型、按项目、按单次请求展示 Token 去向和等效 API 价值，并在 Agent 运行时实时刷新。

![今日概览、请求与会话动态](data/screenshots/today.png)

<table>
  <tr>
    <td><img src="data/screenshots/history.png" alt="按 Agent 汇总的历史用量" /></td>
    <td><img src="data/screenshots/models.png" alt="各模型的速度与费用分布" /></td>
    <td><img src="data/screenshots/session.png" alt="单次会话的逐请求拆解" /></td>
  </tr>
  <tr>
    <td align="center"><sub>历史趋势与热力图</sub></td>
    <td align="center"><sub>模型速度与费用</sub></td>
    <td align="center"><sub>会话逐请求明细</sub></td>
  </tr>
</table>

## 功能特性

- **今日**：等效 API 价值、请求数、Token 数与缓存命中率、会话活动时间线，以及当日使用的模型明细。
- **历史**：按日或按周汇总各 Agent 用量，附带年度热力图、连续使用天数、最活跃会话，以及按项目/模型的排行。
- **模型**：对比各模型的首字延迟（TTFT）与输出速度（tok/s）分布（P10–P90、P25–P75 与中位数）。
- **会话**：支持全文搜索所有会话，点开即可逐请求查看上下文构成、缓存命中占比与累计费用；子 Agent 对话会自动折叠到父会话中。
- **用量限额**：展示各限额窗口的已用比例与重置倒计时。Codex 的限额来自本地日志（仅在本机运行时更新），超过一小时会自动标注数据时间；在「设置」中开启 **在线查询用量限额** 后，可直接向 Anthropic 与 OpenAI 查询 Claude 和 Codex 的实时限额（涵盖其他设备的用量）。
- **订阅方案**：自动识别 Claude Code 与 Codex 的订阅方案，并内置各 Agent 常见套餐的标价预设。在「设置」里填好自己的月费后，「历史」页和 `lanner report` 会自动计算等效 API 价值相当于订阅费的倍数。
- **价格表**：拉取自 [models.dev](https://models.dev) 并以 [OpenRouter](https://openrouter.ai) 补全，支持 5 分钟与 1 小时缓存写入单价；未定价模型可自由映射到已有模型或自定义单价。
- **终端模式**：提供 `lanner report` 和 `lanner status`，支持纯文本或 JSON 输出，方便接入状态栏与脚本。
- **多语言**：内置英文与简体中文，可在「设置」中实时切换（无需重启）。欢迎参考[参与翻译](#参与翻译)补充更多语言。

## 等效 API 价值

Lanner 按各服务商的官方 API 单价折算每一次请求（包含缓存读取与写入）。如果你使用 API Key 按量付费，这就是实际账单；如果你使用包月订阅，则请把它当作「这批工作如果走 API 值多少钱」的使用价值参考，而非实际支付的费用。

## 支持的 Agent

| Agent | 读取的日志路径 | 环境变量覆盖 |
| --- | --- | --- |
| Claude Code | `~/.config/claude/projects`、`~/.claude/projects` 及 Claude 桌面端本地 Agent 会话 | `CLAUDE_CONFIG_DIR` |
| Codex | `~/.codex/sessions` 与 `~/.codex/archived_sessions`（含压缩日志） | `CODEX_HOME` |
| Antigravity | `~/.gemini/antigravity*/conversations` 与 `~/.config/antigravity/conversations` | `ANTIGRAVITY_DATA_DIR` |
| Grok Build | `~/.grok/sessions` | `GROK_HOME` |
| Pi | `~/.pi/agent/sessions` | `PI_CODING_AGENT_DIR` |

除 `ANTIGRAVITY_DATA_DIR` 外，其余环境变量均与对应 Agent 自身约定一致，支持用英文逗号分隔多个目录。

恢复、分叉或归档产生的重复请求会自动去重，只统计一次。

## 隐私说明

Lanner 只做本地只读解析，你的对话日志绝不会离开本机。默认情况下，唯一的网络请求是每天一次（或手动触发）从 models.dev 与 OpenRouter 下载公开的价格表。

**在线查询用量限额** 默认关闭。开启后，Lanner 会读取本地 `claude` 与 `codex` CLI 保存的登录凭据，直接向签发该凭据的 Anthropic / OpenAI 接口查询当前限额（应用开启时每 5 分钟一次；执行 `lanner report` / `lanner status` 且距上次查询超过 5 分钟时触发一次）。Lanner 绝不保存、续期或向其他地址发送你的凭据；凭据过期时会提示过期日期并交由原 CLI 自行续期。Claude 桌面端将凭据保存在应用内部，Lanner 无法读取，因此查询 Claude 限额需要登录 `claude` CLI。最近一次查询结果（不含凭据）会缓存在 `~/.cache/lanner/limits.json`。

为了识别当前订阅方案，Lanner 仅读取 Claude Code 的 `~/.claude.json` 中的套餐字段以及 Codex 限额附带的方案类型。你在「设置」中的偏好保存在 `~/.config/lanner/settings.toml`。

日志解析结果会缓存到 `~/.cache/lanner`，后续启动仅增量读取变动文件。

## 安装

### Flatpak（任意 Linux 发行版）

从 [Latest Release](https://github.com/Konakonai/lanner/releases/latest) 下载 `lanner-x86_64.flatpak` 后安装：

```sh
flatpak remote-add --user --if-not-exists flathub https://dl.flathub.org/repo/flathub.flatpakrepo
flatpak install --user lanner-x86_64.flatpak
```

Flatpak 沙箱仅申请对默认 Agent 日志目录的只读权限。如果你通过环境变量修改了日志目录，需要额外授予该目录的只读权限：

```sh
flatpak override --user --filesystem=/path/to/logs:ro io.github.konakonai.Lanner
```

### Nix

```sh
nix run github:Konakonai/lanner
```

在基于 Flake 的 NixOS 或 Home Manager 配置中，添加该仓库为 input，并安装 `inputs.lanner.packages.${pkgs.stdenv.hostPlatform.system}.default`。

### Arch Linux

[`packaging/aur/`](packaging/aur/PKGBUILD) 目录下提供了可直接构建的 `PKGBUILD`：

```sh
cd packaging/aur && makepkg -si
```

### 从源码编译

需要较新的稳定版 Rust 工具链、`pkg-config`，以及 GTK 4.18+、libadwaita 1.8+ 与 SQLite 的开发包：

```sh
cargo build --release
install -Dm755 target/release/lanner -t ~/.local/bin
install -Dm644 data/io.github.konakonai.Lanner.desktop -t ~/.local/share/applications
install -Dm644 data/io.github.konakonai.Lanner.svg -t ~/.local/share/icons/hicolor/scalable/apps
```

## 终端使用

```sh
lanner report                        # 查看今日各 Agent 汇总（含订阅与限额）
lanner report -r 30d -b project      # 范围：today, yesterday, 7d, 30d, 90d, all
lanner report -r 7d -b model --json  # 分组：agent, model, project, session
lanner status                        # 输出单行 JSON，适合状态栏组件
lanner prices                        # 手动刷新模型价格表
```

## 价格配置

未匹配到价格的模型会按 `$0` 计并在顶部横幅提示。在主菜单打开 **价格…** 即可将未知模型映射到价格表中的已有模型（例如 `gemini-3-pro-preview`）。映射与自定义价格保存在 `~/.config/lanner/prices.toml`：

```toml
[alias]
"gemini-pro-default" = "gemini-3-pro-preview"

# 单位：美元 / 百万 Token
[model."my-local-model"]
input = 0.0
output = 0.0
cache_read = 0.0
cache_write = 0.0
```

## 参与翻译

翻译文件采用 gettext PO 格式放在 [`po/`](po) 目录，编译时会自动内嵌进二进制。新增语言只需将 `po/lanner.pot` 复制为 `po/<语言代码>.po`（如 `ja.po`、`de.po`），使用任意 PO 编辑器翻译后提 PR 即可。改动代码中的文案后，运行 `po/update.sh`（需 GNU gettext 1.0+）即可同步模板与所有翻译文件。CLI 输出保持英文以方便脚本解析。

## 开发

```sh
nix develop
cargo run
cargo test
```

单元测试基于 `tests/fixtures` 中的合成日志运行。若想在不读取真实日志的情况下体验界面或截屏，可用 `tools/demo-home.py` 生成一份虚拟数据目录：

```sh
python3 tools/demo-home.py /tmp/lanner-demo --online-limits
HOME=/tmp/lanner-demo XDG_CACHE_HOME=/tmp/lanner-demo/.cache XDG_CONFIG_HOME=/tmp/lanner-demo/.config cargo run
```

设置 `LANG=zh_CN.UTF-8` 或在「设置 → 常规 → 语言」中即可切换为中文界面。

## 社区友链

- [LINUX DO](https://linux.do) — 新的理想型社区，技术爱好者的聚集地。

## 许可证

GPL-3.0-or-later，详见 [LICENSE](LICENSE)。

Lanner 与 Anthropic、OpenAI、Google 或 xAI 无任何隶属关系，相关产品名称归各自所有者所有。
