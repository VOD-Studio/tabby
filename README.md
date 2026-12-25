# tabby

<p align="center">
  <img src="docs/mascot.png" alt="tabby 吉祥物：抱着终端的橘猫" width="240">
</p>

终端里的 [Mahoro](https://github.com/VOD-Studio/mahoro) / [mihomo](https://github.com/MetaCubeX/mihomo)（Clash.Meta）中文控制台。支持 Linux 与 macOS，可连接现有内核，也可托管 Mahoro 或 mihomo。

[官网](https://vod-studio.github.io/tabby/) · [中文文档](https://vod-studio.github.io/tabby/docs/)

![概览页](docs/screenshots/overview.png)

## 特性

- **代理管理**：节点切换与测速、Providers 更新、规则查询、连接管理。
- **实时监控**：流量、内存与内核日志，断线自动重连。
- **内核托管**：下载与升级、订阅管理、TUN、登录启动、系统代理。
- **终端交互**：键盘与鼠标操作、多控制器切换、内置与自定义主题。

## 安装

预编译包支持 Linux x86_64 / aarch64（glibc ≥ 2.35）和 macOS 12+（Apple Silicon / Intel）。

| 方式 | 安装 |
| ---- | ---- |
| 发布包 | 从 [Releases](https://github.com/VOD-Studio/tabby/releases) 下载。`-with-mahoro` / `-with-mihomo` 包附带对应内核 |
| Homebrew | `brew install vod-studio/tabby/tabby-mihomo`，自动安装对应平台的预编译包 |
| Arch Linux | 使用 [`PKGBUILD`](packaging/arch/PKGBUILD)：`cd packaging/arch && makepkg -si` |
| 源码 | 使用当前稳定版 Rust，克隆仓库后执行 `cargo install --locked --path .` |

Homebrew 与 Arch 包不附带内核，可由 tabby 下载或另行安装 `mahoro` / `mihomo`。Arch 包与 Tabby 终端共用 `/usr/bin/tabby`，不能共存。

<details>
<summary>发布包校验与解压</summary>

下载同一版本的 `SHA256SUMS`，将下面的 `archive` 替换为所下载的文件名。校验通过后解压，确保 `~/.local/bin` 在 `PATH` 中。

```sh
# Linux x86_64，带 mahoro（也可选择 -with-mihomo）
archive='tabby-0.5.1-x86_64-unknown-linux-gnu-with-mahoro.tar.gz'
awk -v archive="$archive" '$2 == archive' SHA256SUMS | sha256sum --check -
```

macOS 将校验命令中的 `sha256sum --check -` 换成 `shasum -a 256 --check -`。从浏览器下载的包如果带有 `com.apple.quarantine` 属性，可在校验通过后、解压前运行 `xattr -d com.apple.quarantine "$archive"`。

```sh
mkdir -p "$HOME/.local"
tar -xzf "$archive" -C "$HOME/.local" --strip-components=1
```

</details>

## 快速开始

```sh
tabby                                              # 首次无配置时连接 http://127.0.0.1:9090
TABBY_SECRET=your-secret tabby --url http://192.168.1.1:9090
```

用 `--profile` 选择配置，`--theme` 指定主题。完整参数见 `tabby --help`。命令行参数优先于对应的 `TABBY_*` 环境变量。

命令行中的 `--secret` 会暴露在进程列表中，建议使用环境变量或配置文件。连接控制器时忽略 `HTTP_PROXY` 等代理变量。

## 非交互式 CLI

直接运行 `tabby` 进入 TUI。子命令可以从脚本或 AI agent 调用，无需终端。控制器命令沿用 `--profile`、`--url`、`TABBY_*` 和配置文件的选择规则。把连接参数放在子命令之前。

```sh
tabby profiles list --json
tabby --profile core status --json
tabby --profile core proxies list --json
tabby --profile core proxies select --group '节点选择' --node '香港 01' --json
tabby --profile core proxies unfix --group '智能选路' --json
tabby --profile core connections list --json
tabby --profile core logs --level warning --follow --limit 10
```

`--json` 将执行结果以单行 JSON 写到 stdout。成功返回 `{"ok":true,"data":…}` 和退出码 0。执行失败返回 `{"ok":false,"error":{"code":…,"message":…}}` 和退出码 1。参数错误写到 stderr，退出码为 2。脚本可用 `error.code` 判断失败原因。

`logs`、`traffic`、`memory` 和 `connections watch` 默认在 5 秒内采样。日志最多取 20 条，其他流取一条。可用 `--limit` 和 `--timeout-secs` 调整。使用 `--follow` 时，每条事件立即输出一行 JSON，达到指定限制或流结束时输出计数。

`rules list`、`providers`、`mode` 和 `settings` 可操作当前选定的控制器。`mode set` 和 `settings set` 修改运行配置。托管内核要在重启后继续使用新设置时，使用 `core set`。

```sh
tabby core status --json
tabby core start --json
tabby core set mode rule --json
tabby core dns set nameserver '["1.1.1.1"]' --json
tabby rules override add 'AND,((DOMAIN,api.rua.plus),(DST-PORT,29888)),DIRECT' --json
tabby rules override list --json
tabby subscriptions import --file direct.yaml --json
tabby subscriptions list --json
tabby subscriptions update --due --json
tabby subscriptions background get --json
```

`core` 和 `subscriptions` 使用 `config.toml` 的 `[core]`。后台更新默认开启。用 `tabby subscriptions background set off` 关闭，`set on` 重新开启。已有自己的定时器时，可关闭内置任务，继续调用 `tabby subscriptions update --due`。

订阅列表省略来源地址和 age 私钥。导入支持 `--url-stdin` 和 `--age-key-file`，便于通过管道或文件传入这些值。

`rules override` 使用同一个 `[core]`。前置规则跨订阅切换和自动更新生效。用 `set <序号> <规则>` 修改、`remove <序号>` 删除、`move <原序号> <新序号>` 调整优先级，或用 `clear` 清空。序号从 1 开始。在 TUI 规则页按 `o` 可编辑同一份列表。

改变托管内核运行配置的命令会在保存后尝试重载。成功响应中的 `applied: false` 表示已保存，下次启动时生效。重载失败返回 `RELOAD_FAILED`，可用 `core reload` 重试。开启 TUN 前需要系统授权。缺少授权时，`core set tun on` 返回 `AUTH_REQUIRED`。

用 `tabby --help` 或 `tabby <子命令> --help` 查看所有命令和参数。

## 配置

配置文件为 `$XDG_CONFIG_HOME/tabby/config.toml`，Linux 默认 `~/.config/tabby/config.toml`，macOS 默认 `~/Library/Application Support/tabby/config.toml`。文件不存在时使用默认值。

```toml
default = "local"
theme = "terminal"

[profiles.local]
url = "http://127.0.0.1:9090"
secret = "your-secret"       # 明文保存
```

添加多个 `[profiles.<名称>]` 可连接不同控制器，按 `P` 选择，再按 `Enter` 切换。Tabby 会将选择记录在状态目录的 `last-controller.toml`。下次启动时，未显式指定配置名、地址或密钥就会恢复该选择。对应的配置已删除或改名时，回退到 `default` 或内置地址。`P` 菜单里的「启动参数指定」仅用于当前会话。

<details>
<summary>主题与交互配置</summary>

内置终端配色、Tokyo Night、Catppuccin、Gruvbox、Nord、Dracula 与 Clay 等主题，按 `C` 预览并保存。

自定义主题放在配置目录的 `themes/<名称>.toml`：

```toml
extends = "tokyo-night"

[colors]
accent = "#ff9e64"
bg = "#16161e"
```

颜色支持 `#rrggbb`、ANSI 16 色名称或 `reset`。配置文件中的 `[theme_overrides]` 可覆盖当前主题的颜色。

在配置文件顶层设置 `icons = "nerd"` 可启用 Nerd Font v3 图标（默认 `unicode`）；`mouse = false` 可关闭鼠标操作，保留终端原生选择。

</details>

## 托管内核

添加以下配置后，运行 `tabby --profile core`。在「订阅」页按 `a` 导入 URL 或文件。第一份订阅会自动启用，之后可选中其他订阅并按 `Enter` 切换。支持 Clash YAML、分享链接列表与 age 加密订阅。

```toml
default = "core"

[core]
# kind = "mahoro"             # 默认 mahoro；设为 "mihomo" 可回退使用 mihomo
# binary = "/usr/bin/mahoro"  # 可选，指定自行管理的内核
```

省略 `binary` 时，Tabby 默认托管 `mahoro`（设 `kind = "mihomo"` 可切回 `mihomo`），优先使用数据目录里的 `core/bin/<内核>`（也会将随包内核复制到这里），其次查找 `PATH` 中对应的可执行文件。找不到内核时会询问是否下载。设置页可管理内核升级、TUN、DNS、登录启动与系统代理。

退出 Tabby 后，托管内核会继续运行。需要停止时，在设置页选择「停止内核」。默认 Mixed 端口为 `7890`，运行多个客户端时应使用不同端口，并只在一套内核上启用 TUN 自动路由。

退出 TUI 后，Tabby 默认继续更新订阅。Linux 需要 systemd 用户管理器，macOS 需要 launchd 图形登录会话。有开启自动更新的 URL 订阅时，Tabby 才创建后台任务，约每 5 分钟检查一次是否到期。按 `7` 可在「托管内核」下关闭「后台更新订阅」，重启后仍保持关闭。按 `8` 进入订阅页，用 `t` 切换单份订阅的自动更新，`i` 设置间隔。

<details>
<summary>运行机制与安全须知</summary>

- **运行与数据**：优先使用 systemd 用户单元或 macOS launchd，否则以独立进程运行。数据位于 `$XDG_DATA_HOME/tabby/core/`（Linux 默认 `~/.local/share/tabby/core/`，macOS 默认 `~/Library/Application Support/tabby/core/`）。`home/config.yaml` 自动生成，不要手改；自行指定或从 `PATH` 找到的内核不由 tabby 升级。
- **订阅与密钥**：支持自动更新；age 仅支持 X25519，私钥明文保存在 `subscriptions.toml`。含敏感信息的文件权限为 0600。
- **Linux TUN**：通过 `pkexec` 或 `sudo setcap` 给内核授予所需能力。内核以普通用户运行。`nosuid` 挂载会阻止授权，升级内核后需重新授权。
- **macOS TUN**：将内核改为 root 所有并设置 setuid。**任何能执行该文件的本机用户都能以 root 权限运行它**，仅建议在个人独用设备开启。`nosuid` 或 `noowners` 挂载会阻止提权，升级内核后需重新授权。
- **系统代理**：支持 GNOME、MATE、Cinnamon、KDE 与 macOS。关闭代理或通过 Tabby 停止内核时，Tabby 会尝试恢复原值。内核在 Tabby 外退出时，可到设置页关闭系统代理。
- **验证范围**：真实 TUN、提权、桌面代理及注销后登录尚未验证；macOS 系统集成功能目前仅有单元测试。

</details>

## 操作

| 按键 | 操作 |
| ---- | ---- |
| `1`–`8` / `Tab` / `Shift+Tab` | 切换页面 |
| `j` `k` / `gg` `G` / `Ctrl+d` `Ctrl+u` | 列表移动、首尾跳转、翻页 |
| `Enter` / `/` | 选择或查看详情 / 过滤列表 |
| `P` / `C` | 切换控制器 / 主题 |
| `r` / `m` | 刷新或重试 / 切换代理模式 |
| `?` / `Esc` | 当前页面帮助 / 关闭弹窗或清除过滤 |
| `q` / `Ctrl+C` | 退出 |

鼠标支持单击选择、双击确认、滚轮滚动与拖动滚动条。页面专用按键见 `?`；过滤后，批量更新或关闭仅作用于匹配项。

## 兼容性与排障

- 推荐使用 Mahoro 或 mihomo。原版 Clash 仅支持通用功能，不支持的操作会禁用；兼容性仅由样本与单元测试覆盖。
- 最小终端尺寸为 50×15，小窗口会自动简化布局。控制器不可达时按 `r` 重试，或按 `P` 切换配置。
- Tabby 自身日志位于 `$XDG_STATE_HOME/tabby/tabby.log`（Linux 默认 `~/.local/state/tabby/tabby.log`，macOS 默认在数据目录）。用 `RUST_LOG=tabby=debug tabby` 开启调试日志。界面的「日志」页显示内核实时日志。托管内核无法启动时，可按启动方式查阅 [journal 或 `core.log`](https://vod-studio.github.io/tabby/docs/troubleshooting/#去哪里看日志)。

## 开发

```sh
make check     # fmt + clippy -D warnings + test（测试在临时 XDG 目录下运行）
make bench     # 用本地样本测量连接快照的处理性能
make help      # 全部目标：dist、audit、cut-release …
```

连接基准使用固定的 mihomo 样本，测量 100、1,000 和 10,000 条连接的 JSON 解码、连接统计、跨帧速率计算，以及连接表的可见行查询。连接表用例覆盖有无过滤条件时读取 16 行窗口、取得光标所在行，以及替换连接数据后读取选中行。样本构造和上一帧的准备在计时之外，解码和速率计算包含释放结果的时间。基准在内存中运行，使用临时 XDG 目录，与正在运行的 Clash 或 mihomo 隔离。

用同一台机器、同一 Rust 工具链和相近的系统负载进行比较。结果默认写到 `target/criterion/`。`--test` 只检查所有用例能否运行，可用于快速验证。

```sh
make bench BENCH_ARGS='--test'
make bench BENCH_ARGS='--save-baseline before'  # 修改前
make bench BENCH_ARGS='--baseline before'       # 修改后
```

官网和文档在 `site/`。使用该目录 `package.json` 声明的 Bun 版本，运行 `make site-check` 检查并构建，或在 `site/` 执行 `bun install --frozen-lockfile` 和 `bun run dev` 开启本地预览。网站相关改动合入 `main` 后由 GitHub Actions 部署到 GitHub Pages。

- 设计文档：[TUI](docs/plans/2026-11-05-tabby-tui.md)、[托管内核](docs/plans/2026-11-06-managed-core.md)、[macOS](docs/plans/2026-11-11-macos.md)
- 贡献约定：[AGENTS.md](AGENTS.md) · 版本记录：[CHANGELOG.md](CHANGELOG.md)

## 许可证

[MIT](LICENSE)。Mahoro 与 mihomo 均为独立程序，遵循 GPL-3.0；`-with-mahoro` / `-with-mihomo` 发布包里的内核未经修改，许可证与源码说明分别在 `share/licenses/tabby/mahoro/` 与 `share/licenses/tabby/mihomo/`。Rust 依赖的许可证见 `share/licenses/tabby/THIRD-PARTY-LICENSES`。
