# tabby：托管内核实施方案

- 日期：2026-11-06
- 状态：已完成（2026-11-06）。实现记录见 §15 各项；TUN 的真机授权与路由、真实的 pkexec / sudo、GNOME / KDE 桌面、注销再登录没有验证，见各项记录里的“没有验证”。M8（2026-11-09）补了订阅与 DNS 的界面；M9（2026-11-09）加了 `PATH` 查找、随包内核与发布包，见 §15 第 13–16 项。
- 前置：主方案 `2026-11-05-tabby-tui.md`（M0–M6）。本方案取代其 §1 中“不管理内核进程”“不编辑订阅或 YAML 配置文件”两条非目标。
- 参照：FlClash（`chen08209/FlClash`，2026-11-06 的 main 分支），下文引用的路径都相对于它的仓库根目录。

本文记录 Linux 托管功能的设计与实施。当前操作参见[内核生命周期](https://vod-studio.github.io/tabby/docs/manage/kernel/)。macOS 的进程管理、权限和系统集成见 [macOS 方案](2026-11-11-macos.md)。

## 1. 目标与范围

在“连接外部控制器”之外，tabby 可以自己管理一个 mihomo 内核：下载内核、导入订阅、生成运行配置、在后台常驻、开 TUN。体验向 FlClash 看齐；连上内核之后的七个页面、`ApiClient`、`Streams`、重连逻辑全部沿用。

**目标**

- 内核在后台常驻：退出 tabby 后内核继续运行，下次启动 tabby 直接接上。
- TUN：授权一次（`setcap`），之后开关不再要求密码。
- 订阅：URL 和本地文件两种；YAML 配置和分享链接列表（纯文本或 base64）都能导入；显示用量和到期时间；可自动更新。
- 内核：tabby 从 MetaCubeX/mihomo 的 release 下载并校验，在界面里更新；也可以指定自己的二进制。
- 可选：登录时自动启动内核、设置 GNOME / KDE 系统代理、导入 age 加密的订阅。

**非目标**

- 不内嵌 Go 内核（FlClash 的 FlClashCore 做法），只用官方 mihomo 二进制，通过 external-controller 控制。
- 不支持 JS 脚本覆写（需要嵌入 JS 引擎）。
- 不常驻 root 进程，不做 FlClash 的 helper 服务（理由见 §2、§8）。
- 不为订阅更新常驻额外的 tabby 进程。退出后的更新交给可选的用户定时任务。
- 不做 macOS / Windows 的授权和自启；进程管理的后备方案（§5.3）保持可移植，其余只在 Linux 上验证。

## 2. FlClash 调研结论

| 项               | FlClash 的做法                                                                                                                                                                                                                                                            | 源码                                                                                      |
| ---------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ----------------------------------------------------------------------------------------- |
| 内核             | 自有 Go 程序 FlClashCore，基于作者 fork 的 Clash.Meta（`FlClash` 分支），随 App 打包、随 App 更新；与界面经 unix socket（`/tmp/FlClashSocket_<id>.sock`）通信，external-controller 默认关闭                                                                               | `core/`、`.gitmodules`、`services/helper/src/service/hub.rs`                              |
| TUN 授权（首选） | 有 systemd 且不是 AppImage 时，经 pkexec 安装 root 系统服务 `flclash-helper`（`/etc/systemd/system/flclash-helper.service`），监听 `/run/flclash/helper.sock`（0660，按 peer uid 只放行安装者）；helper 核对内核 sha256（编译时写死）后以 `setresuid(uid, 0, 0)` 启动内核 | `lib/common/system.dart::authorizeCore`、`services/helper/src/service/linux.rs`、`hub.rs` |
| TUN 授权（后备） | 无 systemd：`chown root:<gid> && chmod 4750`，内核变成 setuid root；AppImage 直接报错（只读 nosuid 挂载）                                                                                                                                                                 | `system.dart::linuxElevationShell`                                                        |
| 提权方式         | 先 `pkexec`；退出码 127（没有 polkit agent，平铺窗口管理器常见）时改用 `sudo`；126 是用户取消，不再重试                                                                                                                                                                   | `lib/common/linux_elevation.dart`                                                         |
| 后台             | 关窗口默认最小化到托盘（`minimizeOnExit = true`）；真正退出时内核一起停                                                                                                                                                                                                   | `lib/models/config.dart`、`lib/manager/window_manager.dart`                               |
| 自启             | `autoLaunch` 登录时启动 App，`silentLaunch` 启动后隐藏窗口，`autoRun` 打开 App 即启动代理                                                                                                                                                                                 | `lib/common/launch.dart`、`lib/bootstrap.dart`                                            |
| 订阅类型         | `ProfileType { file, url, custom }`                                                                                                                                                                                                                                       | `lib/enum/enum.dart`                                                                      |
| 订阅下载         | UA `FlClash/v<版本> clash-verge Platform/<os>`；名字取 `content-disposition`，用量取 `subscription-userinfo`；默认每 1 天自动更新                                                                                                                                         | `lib/common/package.dart`、`lib/models/profile.dart`、`lib/common/constant.dart`          |
| 非 YAML 订阅     | 先校验配置；不通过就按分享链接列表（纯文本或 base64）用 mihomo 的 `convert.ConvertsV2Ray` 转换，写成 `{proxies: [...]}` 再校验                                                                                                                                            | `lib/core/controller.dart::validateProfile`、`core/proxy.go::handleConvertProxies`        |
| 加密订阅         | age 加密的配置要求输入密钥，解密后原地写回明文                                                                                                                                                                                                                            | `controller.dart::validateProfile`                                                        |
| 覆写             | 订阅只允许覆盖 DNS 相关的键（`normalProfileKeys`：listen、ipv6、enhanced-mode、fake-ip-filter、nameserver 等），另有 JS 脚本覆写                                                                                                                                          | `lib/enum/enum.dart`                                                                      |
| 系统代理         | Linux 上按桌面调 `gsettings`（GNOME / MATE）或 `kwriteconfig6/5`（KDE）                                                                                                                                                                                                   | `plugins/proxy/lib/src/linux_proxy.dart`                                                  |
| 默认值           | mixed-port 7890；TUN stack `mips`（fork 专有，官方 mihomo 没有），MTU 9000                                                                                                                                                                                                | `lib/models/clash_config.dart`                                                            |

**与 FlClash 不同之处及原因**

- **内核**：Rust 程序嵌不进 Go 内核，只能用官方二进制，走 external-controller。
- **TUN 授权**：不照搬 helper。helper 靠固定的 sha256 防止被替换成任意 root 程序，而 FlClash 的内核只随 App 更新；tabby 要自己下载、升级内核，每次升级都得重新授权、更新这个值。改用 `setcap cap_net_admin,cap_net_bind_service=+ep` 加 `systemd --user`，这是 mihomo 官方文档推荐的非 root 运行方式：没有 root 常驻进程，权限只到网络管理这一层。代价是替换二进制会丢掉文件能力，升级后要重新授权一次（§8）。
- **后台常驻**：TUI 没有托盘，“后台”就是内核作为独立进程活过 tabby。
- **分享链接订阅**：不在 Rust 里重写转换器，把链接列表写成 file 类型的 `proxy-providers`，让 mihomo 自己解析（provider 本来就接受这种格式，FlClash `core/proxy.go` 的注释也提到）。区别是节点出现在 provider 里，代理页已经能显示和测速 provider 节点（主方案 第 41 项后续修复）。
- **加密订阅**：mihomo 有 `-age-secret-key` 参数，但生成运行配置需要明文（§7），所以和 FlClash 一样由 tabby 解密。
- **TUN stack**：默认 `mixed`（官方 mihomo 没有 `mips`）。

## 3. 方案总览

```mermaid
flowchart LR
  P[P 切换配置] -->|外部 profile| X[连 url/secret]
  P -->|托管内核| S[core::ensure_running]
  S -->|有 state.toml 且控制器可达| X2[连 127.0.0.1:port + secret]
  S -->|未运行| G[生成 config.yaml] --> R[systemd-run --user 启动] --> W[等控制器就绪] --> X2
  X & X2 --> A[App::connect → 现有七个页面 + 订阅页]
  W -->|超时或退出| E[错误页：journal 最后 20 行]
```

- 新模块 `src/core/`：`mod.rs`（`ManagedCore`：路径、状态、`ensure_running` / `stop` / `restart`）、`supervisor.rs`（§5）、`install.rs`（§6）、`subscription.rs`（§7.1）、`runtime.rs`（运行配置生成，§7.2）、`privilege.rs`（§8）、`sysproxy.rs`（§9.2）。
- 所有外部命令（`systemd-run`、`systemctl`、`journalctl`、`getcap`、`pkexec`、`sudo`、`mihomo -t`）经同一个 `Runner` 接口执行：生产实现用 `tokio::process`，测试实现记录参数、返回预设结果。
- 后台工作照旧：`App::spawn` 里跑，结果以 `Msg` 发回，只有主循环改状态。新增 `Msg::Core(CoreEvent)`（启动进度、失败原因、下载进度、授权结果）和 `Msg::Subscription(...)`。
- 托管内核在 `P` 弹窗里是固定的一行 `托管内核`，内部 profile 名为 `core`：`default = "core"` 或 `--profile core` 选中它。用户 profile 不能叫 `core`（读取配置时报错，写明是哪一行）。没有 `[core]` 段时不显示这一行。
- 切到托管内核时，`App::connect` 之前先 `ensure_running`。期间画面是转圈和当前步骤（`正在下载内核…`、`正在启动内核…`、`等待控制器…`）；失败显示错误页，`r` 重试，`P` 可以切走。

## 4. 文件布局

数据目录取 `ProjectDirs::data_local_dir()`（Linux 上是 `$XDG_DATA_HOME/tabby`，即 `~/.local/share/tabby`）：

```
<data>/core/
├── bin/mihomo                # tabby 下载或从随包内核复制的二进制
├── bin/mihomo.shipped        # 随包内核的复制记录（大小与修改时间）
├── home/                     # mihomo -d；geo 数据、cache.db 也在这里
│   ├── config.yaml           # 生成的运行配置，0600（含 secret）
│   └── providers/<id>.txt    # 分享链接订阅包装成的 provider 文件
├── profiles/<id>.yaml        # YAML 订阅原文或分享链接生成的外层配置，0600
├── subscriptions.toml        # 订阅列表与元数据，0600（含 URL token 与 age 密钥）
├── settings.toml             # 托管内核的设置（§7.3）
├── state.toml                # 控制器地址、secret、unit 名、后备模式下的 pid，0600
└── core.log                  # 后备模式或 macOS launchd 下内核的 stdout/stderr
```

- `state.toml` 第一次使用时生成：控制器端口取 `bind 127.0.0.1:0` 拿到的空闲端口；secret 是从 `/dev/urandom` 读的 32 字节，转成十六进制（不引入随机数 crate）；unit 名 `tabby-mihomo-<8 位十六进制随机后缀>`，因此不同数据目录（例如测试时的临时目录）互不冲突。
- 控制器密钥存于 `state.toml` 和 `config.yaml`。启动参数和单元属性里没有密钥。
- 这些文件都是 tabby 自己写的，不放进 `config.toml`。

## 5. 进程管理

### 5.1 systemd 用户单元（首选）

- 判定：`$XDG_RUNTIME_DIR/systemd/private` 存在，或 `systemctl --user is-system-running` 输出 `running` / `degraded`。
- 启动：没有单元文件时用临时单元（transient unit），不在 `~/.config/systemd/user` 落文件：

  ```
  systemd-run --user --unit=<unit> --collect \
    -p Restart=on-failure -p RestartSec=2 \
    -- <bin> -d <data>/core/home -f <data>/core/home/config.yaml
  ```

  有单元文件（开了自启，§9.1）时改用 `systemctl --user start <unit>`。

- 停止：`systemctl --user stop <unit>`。内核收到 SIGTERM，自己清理 TUN 的路由（与 FlClash helper 的 `request_exit` 同理）。
- 重启：`systemctl --user restart <unit>`，不用 `POST /restart`。文件能力在 execve 时生效，两种方式都会重新 exec，但走 systemd 能把内核的退出码和日志都留在 journal 里。
- 日志：内核起不来时读 `journalctl --user -u <unit> -n 20 -o cat --no-pager`，放进错误页。控制器起来之后的日志照旧走 `/logs` WS。
- 局限：临时单元随用户会话结束而停止（没开 linger 时注销即停）。登录后自动运行要靠 §9.1 的单元文件。

### 5.2 接上已在运行的内核

`ensure_running` 的顺序：

1. 读 `state.toml`，用里面的 secret 请求 `GET /version`。成功就直接用，不动进程。
2. 失败：查单元状态。`active` / `activating` 时等控制器就绪（每 200 ms 探测一次，最多 10 s）；否则重新生成 `config.yaml` 并启动（§5.1）。
3. 超时，或单元进入 `failed`：错误页显示 `内核启动失败` 和 journal 最后 20 行。
4. 控制器端口被别的进程占用（`/version` 返回 401，或返回的不是 mihomo）：报 `端口 <port> 已被其他程序占用`，不去碰那个程序。

### 5.3 后备：独立进程组

没有 systemd 用户实例时使用：

- `std::process::Command` 设 `process_group(0)`，stdin 接 null，stdout / stderr 写入 `core.log`（启动前把旧日志改名为 `core.log.1`），pid 记进 `state.toml`。
- 存活检查：Linux 比对 `/proc/<pid>/stat` 中的启动时间和 `state.toml` 中的记录。macOS 比对 `ps -o lstart=` 输出的哈希。这样可以识别 PID 是否已被其他进程复用。
- 停止：`kill -TERM`，5 s 后进程还在就 `kill -KILL`。
- 不会自动拉起崩溃的内核。tabby 在运行时发现内核退出，会在横幅里写 `内核已退出`，按 `r` 重新拉起。

### 5.4 tabby 退出

按 `q` 退出界面后，内核继续运行。到「设置 → 托管内核 → 停止内核」，确认后可以停止进程。停掉后仍选中托管内核，可按 `r` 重新启动。

## 6. 内核安装与更新

- `[core].binary` 已设置：直接用这个路径，不下载也不更新；设置页的 `升级内核` 显示 `由你自己管理`，并且置灰。
- 未设置：用 `<data>/core/bin/mihomo`。文件不存在时，确认框询问 `下载 mihomo <tag>？`，确认后下载：
  1. 请求 `GET https://api.github.com/repos/MetaCubeX/mihomo/releases/latest`，读 `tag_name` 和 `assets[].{name, browser_download_url, digest}`（2026-11-06 实测 v1.19.33，每个资产都带 `sha256:<hex>` 格式的 `digest`）。
  2. 选择资产：
     - amd64：从 `/proc/cpuinfo` 的 flags 判断 x86-64 指令集等级。v3 需要 `avx2 bmi1 bmi2 fma movbe abm f16c xsave`，v2 需要 `sse4_2 popcnt ssse3 cx16`，依次选 `mihomo-linux-amd64-v3-<tag>.gz`、`-amd64-v2-`、`-amd64-v1-`。不选 `amd64-compatible`，构建脚本注释说这种旧式文件名会被移除。
     - arm64：选 `mihomo-linux-arm64-<tag>.gz`，实施时核对 release 上的实际文件名。
     - 其他架构：报 `没有适合 <arch> 的内核，请在 [core].binary 指定`。
  3. 下载过程中计算 sha256，与 `digest` 不一致就丢弃，报 `内核校验失败`。
  4. 用 `flate2` 解压到 `bin/mihomo.new`，设 0755，执行 `mihomo.new -v` 做健全检查，然后 `rename` 替换旧文件（原子操作）。
- 更新：设置页 `升级内核`（托管模式下替代 `POST /upgrade`；`/upgrade` 会原地替换二进制，绕过校验，也绕过这里的版本记录）。`-v` 显示的版本与 `tag_name` 相同时提示 `已是最新`；否则下载、替换，再重启单元。替换后文件能力丢失，TUN 授权状态重新判定（§8）。
- 网络：GitHub 请求不走控制器客户端的 `no_proxy`（那条规则是为了防止控制器请求被绕回内核，主方案 R1）。托管内核正在运行时，经它的 mixed-port 下载；没有运行时直连。`reqwest` 没有开 `system-proxy`，实施时显式构造 `Proxy`。
- 内核的查找顺序（M9 补充，第 13、14 项）：`[core].binary` → `<data>/core/bin/mihomo` → 随包内核 `<prefix>/lib/tabby/mihomo`（先复制到 `bin/mihomo` 再运行）→ `PATH` 里的 `mihomo`（与 `[core].binary` 同样不升级）→ 询问后下载。

## 7. 订阅与运行配置

### 7.1 订阅

- 模型（`subscriptions.toml`）：`id`、`name`、`kind`（`url` / `file`）、`url` 或原始文件路径、`auto_update`（默认开）、`interval_hours`（默认 24，与 FlClash 一致）、`updated_at`、`retry_after`（自动更新失败后最早重试时间）、`usage`（upload / download / total / expire）、`age_key`（可选），以及 `active`（当前订阅的 id）。
- 导入 URL：
  - UA 用 `tabby/v<版本> clash-verge Platform/<os>`。服务端多半按 UA 里是否有 `clash` 字样决定返回 clash-meta 格式；带上 `clash-verge` 是照 FlClash 的做法。
  - 名字：先取 `content-disposition` 的 `filename*=UTF-8''…`（按百分号解码），再取 `filename=`，都没有就用 URL 的 host。
  - 用量：解析 `subscription-userinfo`，复用 Providers 页解析订阅用量的规则（全零读成 `None`）。
  - 下载（第 17–20 项）：走 `settings.toml` 的 `[subscription-download]` 选的方式（直连 / 托管内核的 Mixed 端口 / 用户给的 http、https、socks5 代理），不读代理环境变量，失败后不换方式。没有总时长上限，连续 20 秒（`FETCH_IDLE`）收不到数据才放弃；网络错误、无数据、5xx、408、429 最多共试 3 次（间隔 1 秒、2 秒），其余 4xx 不重试。下载进度经 `SubEvent::Progress` 报给订阅页。
- 导入文件：复制到 `profiles/<id>.yaml`。之后手动更新时重新读原路径；原文件不在了就保留副本并提示。
- 校验（对应 FlClash 的 `validateProfile`）：
  1. 开头是 `age-encryption.org/v1`：要求输入 age 密钥（第 9 项），解密后进入第 2 步。
  2. 执行 `<bin> -t -d <home> -f <文件>`，退出码 0 即通过。
  3. 不通过：当作分享链接列表，写入 `home/providers/<id>.txt`，再生成一个包装配置（provider 名就是订阅名）：

     ```yaml
     proxy-providers:
       <订阅名>:
         {
           type: file,
           path: ./providers/<id>.txt,
           health-check: { enable: true, url: <delay.url>, interval: 600 },
         }
     proxy-groups:
       - { name: 节点选择, type: select, use: [<订阅名>] }
     rules:
       - MATCH,节点选择
     ```

     再执行一次 `-t`。provider 文件必须放在 home 下，因为 mihomo 只接受 `SAFE_PATHS` 以内的路径。

  4. 两次都不通过：拒绝导入，错误信息取 mihomo 输出的第一条 error。
- 写入都先写临时文件再 `rename`，所以更新失败时旧文件不受影响。
- 切换：在订阅页按 `Enter` → 用新订阅重新生成 `config.yaml` → `PUT /configs?force=true`（body 的 `path` 为空，即重新加载 `-f` 指定的文件）→ 复用主方案第 41 项的 `reload_visited`。
- 自动更新：TUI 连接托管内核时每分钟检查一次。「设置 → 托管内核 → 后台更新订阅」默认开启，有自动更新的 URL 订阅时才创建用户定时任务，退出 TUI 后仍会检查到期的订阅。手动关闭后保持关闭。当前订阅更新后重新生成配置，内核运行时重载；下载或校验失败时保留旧内容，30 分钟后再试。
- 删除：需要确认。当前订阅不能删，提示 `先切换到其他订阅`。

### 7.2 运行配置生成

`config.yaml` = 订阅原文去掉 tabby 接管的顶层键，再追加 tabby 的覆盖块。

- **不重新序列化订阅内容**。YAML 解析器只用来定位顶层键的字节范围（`saphyr-parser` 的事件带位置标记），删除范围以外的字节原样保留。如果解析后再输出，未加引号的 REALITY `short-id: 0123` 会被读成数字 83（FlClash 在 `core/short_id.go` 里专门处理过这个问题），锚点、注释、数字写法也会变。
- 追加的覆盖块由 tabby 自己的值生成，用 JSON 写法（flow 风格就是合法的 YAML），所以不需要 YAML 输出库。
- 接管的键：
  - 始终：`external-controller`（`127.0.0.1:<port>`）、`secret`、`profile.store-selected: true`（重启后保留节点选择）。删除 `external-controller-tls` / `-unix` / `-pipe`，防止订阅额外开放控制入口。
  - 来自 `settings.toml`（§7.3）：`mixed-port`、`allow-lan`、`ipv6`、`log-level`、`mode`、`tun`。`port`、`socks-port`、`redir-port`、`tproxy-port` 一律删除；与 FlClash 一样只开一个 mixed 端口，设置页的这几项在托管模式下显示 `托管内核只用 Mixed 端口`。
  - 可选的 DNS 覆盖：`settings.toml` 的 `[dns]`，可覆盖的键照 FlClash 的 `normalProfileKeys`。
- 订阅的顶层不是块状映射（整份是 `{…}`、有多个文档、或者为空）：报 `订阅格式不支持`，不做猜测。

### 7.3 托管内核的设置

- `settings.toml` 的默认值：`mixed-port = 7890`、`allow-lan = false`、`ipv6 = false`、`log-level = "info"`、`mode = "rule"`；`[tun]` 为 `enable = false`、`stack = "mixed"`、`auto-route = true`、`auto-detect-interface = true`、`dns-hijack = ["any:53"]`、`mtu = 9000`。
- 设置页和 `m` 在托管模式下的修改：照旧 `PATCH /configs`，成功后再写进 `settings.toml`，所以重启后仍然生效（外部控制器模式下仍然只改运行时）。在途保护和乱序处理照旧（主方案第 42 项）。
- `[subscription-download]`：`via = "direct" | "core" | "proxy"`（默认 `direct`），`proxy` 为经代理时的地址，切走后仍保留。只影响订阅下载，不进 `config.yaml`。`via = "proxy"` 而没有 `proxy`、或 `proxy` 不是 http/https/socks5/socks5h 地址时，读文件即报错。
- 托管模式下的 `重载配置` = 用当前订阅重新生成配置再重载；确认框正文改为 `用当前订阅重新生成配置？`。

## 8. TUN 授权

- 状态：`getcap <bin>` 的输出含 `cap_net_admin` 即为已授权；每次连上托管内核、每次替换二进制后重新判定。
- 先查挂载：读 `/proc/self/mountinfo`，二进制所在的挂载点带 `nosuid` 时文件能力不生效，直接报 `内核所在分区以 nosuid 挂载，无法授权，请在 [core].binary 指定其他位置`（相当于 FlClash 对 AppImage 的处理）。
- 流程（在设置页打开 TUN，或在概览页按 TUN 开关，且尚未授权）：
  1. 确认框 `开启 TUN 需要授权：tabby 会用 setcap 给内核加上 CAP_NET_ADMIN 和 CAP_NET_BIND_SERVICE。`
  2. 执行 `pkexec /usr/bin/setcap cap_net_admin,cap_net_bind_service=+ep <bin>`。退出码 0 继续；126 视为用户取消，弹提示后结束；127 或者没有 pkexec，进入第 3 步。
  3. 挂起 TUI：停掉 `EventStream`（否则它会和 sudo 抢终端输入），`ratatui::restore()`，在终端里执行 `sudo setcap …`，结束后重新初始化终端和事件流并全屏重绘。
  4. 授权成功：重启单元，等控制器就绪后 `PATCH {"tun": {"enable": true}}`，写入 `settings.toml`。
- 内核更新或用户替换二进制后能力会丢失：判定为未授权时，如果 `settings.toml` 里 TUN 是开的，生成配置时先关掉 TUN，并弹提示 `内核已更新，TUN 需要重新授权`（对应 FlClash 的 `tunAuthorizationFailed`）。
- `[core].binary` 指向系统路径（例如 pacman 安装的 `/usr/bin/mihomo`）时同样可以授权；包管理器升级后能力丢失，处理同上。

## 9. 自启与系统代理

### 9.1 登录时启动内核

- 设置页“托管内核”组的开关 `登录时启动`：写入 `$XDG_CONFIG_HOME/systemd/user/<unit>.service`（`ExecStart` 与 §5.1 相同，加 `Restart=on-failure`、`[Install] WantedBy=default.target`），然后 `systemctl --user daemon-reload && systemctl --user enable <unit>`。
- 关闭：`disable`，删除单元文件，再 `daemon-reload`。
- 打开开关时临时单元可能正在运行：先 `stop` 临时单元，再 `start` 正式单元，中间会有约 1 s 的中断。
- 这是登录时启动，不是开机启动；tabby 不会执行 `loginctl enable-linger`。
- 后备模式（§5.3）下开关置灰，提示 `需要 systemd`。

### 9.2 系统代理

- 照 FlClash 的 `linux_proxy.dart`：按 `XDG_CURRENT_DESKTOP` 选后端。GNOME / MATE / Cinnamon 用 `gsettings set org.gnome.system.proxy …`（mode manual，http、https、socks 指向 `127.0.0.1:<mixed-port>`，再设 ignore-hosts）；KDE 用 `kwriteconfig6`（没有就用 `kwriteconfig5`）写 `kioslaverc` 的 `ProxyType` 等键；其他桌面（包括 Hyprland）开关置灰，提示 `当前桌面不支持系统代理`。
- 在 tabby 里停止内核时恢复系统代理。内核在 tabby 未运行时退出的话，系统代理会指向一个已经关掉的端口：tabby 下次启动时检测到这种情况会弹提示，这是已知局限（R6）。

## 10. 界面变更

- **订阅页**：新增第 8 页（`8`），不打乱现有 1–7 的编号。列表每行：当前标记、名称、类型标签、更新时间（`format::ago`）、用量（与 Providers 页相同的写法）。按键：`a` 添加（输入 URL 或路径）、`Enter` 切换、`u` 更新、`U` 全部更新（有过滤时是匹配的，需确认）、`d` 删除（需确认）、`/` 过滤。外部控制器模式下显示 `states::empty`：`连接的是外部控制器，订阅由它自己管理`，提示 `P 切换到托管内核`。
- **设置页**：新增“托管内核”组（只在托管模式下显示）：内核路径与版本、`升级内核`、`停止内核`、`登录时启动`、`系统代理`。TUN 开关接入 §8 的授权流程。
- **顶栏**：托管模式下内核标签写成 `mihomo v1.19.33 · 托管`。
- **启动与错误**：转圈画面显示当前步骤；错误页标题写出原因（`内核启动失败`、`内核校验失败`、`端口已被占用` 等），正文是 journal 或 `core.log` 的最后几行，按显示宽度截断。
- **帮助浮层、底栏、README**：随各项一起更新。

## 11. 配置

`config.toml` 只新增一个开关段，其余设置在数据目录里，由 tabby 维护：

```toml
default = "core"            # 可选：启动时直接用托管内核

[core]                      # 有这一段才在 P 弹窗里显示“托管内核”
# binary = "/usr/bin/mihomo" # 可选。省略时按 §6 查找内核
```

覆盖优先级照旧（主方案 §5）。`--profile core` / `TABBY_PROFILE=core` 选中托管内核；`--url` 与 `core` 同时给出时以 `--url` 为准，与现在相同：命令行指定的地址优先于 profile。

## 12. 依赖

在主方案 §2 的基础上新增（版本为 2026-11-06 在 crates.io 查到的版本，实施时用 `cargo add` 再确认）：

| crate           | 版本   | 用途                                                        |
| --------------- | ------ | ----------------------------------------------------------- |
| `flate2`        | 1.1.10 | 解压 release 的 `.gz`（默认的 `miniz_oxide` 后端，纯 Rust） |
| `sha2`          | 0.11.1 | 校验下载的内核                                              |
| `saphyr-parser` | 0.3.3  | 定位订阅 YAML 的顶层键（只解析，不输出）                    |
| `age`           | 0.12.1 | 第 9 项：解密订阅                                           |

不引入 OpenSSL；HTTP 下载继续用 `reqwest` + rustls。

## 13. 风险

| 编号 | 风险                                                         | 处理                                                                                                      |
| ---- | ------------------------------------------------------------ | --------------------------------------------------------------------------------------------------------- |
| R1   | 二进制所在分区以 nosuid 挂载时，文件能力不生效               | 授权前查 `/proc/self/mountinfo`，提前报错（§8）                                                           |
| R2   | 升级或替换二进制会丢掉文件能力，TUN 开不起来                 | 每次连上内核、每次替换后用 `getcap` 判定；需要时关掉 TUN 并提示重新授权                                   |
| R3   | 重新序列化 YAML 会改变订阅内容（`short-id`、锚点、数字写法） | 只删除和追加字节，不重新输出（§7.2）                                                                      |
| R4   | secret 泄露                                                  | 不放命令行和 unit 属性；`config.yaml`、`state.toml`、`subscriptions.toml` 设 0600                         |
| R5   | sudo 和 crossterm 的事件读取抢终端输入                       | 执行 sudo 前停掉 `EventStream`，恢复终端；结束后重建（§8）                                                |
| R6   | 内核在 tabby 之外退出，系统代理指向已关闭的端口              | 下次启动 tabby 时检测并提示；文档写明                                                                     |
| R7   | 托管内核与外部内核端口冲突（例如两者都用 7890）              | 启动失败时 journal 里有 `address already in use`，错误页照实显示；设置页可以改 mixed-port                 |
| R8   | 两个内核同时开 TUN 并 auto-route，会互相抢路由               | 文档写明；手动验证时必须先征得用户同意（§14）                                                             |
| R9   | 在 systemd 用户单元里文件能力是否生效                        | `[INFERENCE]` 用户管理器默认没有 `NoNewPrivileges`，能力上限集合是完整的，理论上会生效；第 5 项验收时实测 |
| R10  | GitHub 在部分网络下无法直连                                  | 托管内核运行时经它的 mixed-port 下载；第一次安装失败时提示可以设 `[core].binary`                          |

## 14. 测试与验证

- **单元测试**（沿用主方案 §9：只测真实缺陷）：
  - 运行配置：覆盖后订阅的其余字节完全不变（含 `short-id: 0123`、锚点与别名、注释、CRLF、`---` 开头）；接管的键被删掉，覆盖块只出现一次；flow 风格的顶层和多文档报错。
  - 订阅：各种写法的 `content-disposition`（RFC 5987、带引号、缺失）；`subscription-userinfo` 的缺字段和全零；第 1 次校验失败、包装后通过的路径。
  - 安装：wiremock 模拟 GitHub API 和 `.gz` 资产：`digest` 不一致时拒绝，替换是原子的；按 cpu flags 选资产。
  - 进程管理与授权：用记录参数的 `Runner` 核对 `systemd-run`、`systemctl`、`pkexec`、`sudo` 的参数，以及 126 / 127 等退出码的分支；后备模式用临时目录里的 `#!/bin/sh` 假内核（Unix 下才编译）测启动、存活检查和停止。
  - 接上已运行的内核：wiremock 控制器分别返回 200 / 401 / 连接拒绝。
- **不用单元测试覆盖**：真实的 systemd、setcap、pkexec、gsettings 这些都只做手动验证。
- **手动验证**（每项都做，遵守 AGENTS.md）：
  - 用临时的 `XDG_CONFIG_HOME`、`XDG_DATA_HOME`、`XDG_STATE_HOME`；unit 名带随机后缀，不会和真实环境冲突。
  - 控制器端口用随机分配的；mixed-port 改成 17890 一类不冲突的端口，不碰 FlClash 的 9090 和 7890。
  - 订阅用本地 `http.server` 提供的 DIRECT-only 配置和分享链接列表，不用真实机场。
  - TUN 的实测会改动本机路由：先征得用户同意（FlClash 也开着 TUN，R8）。
  - 结束时：停掉单元，删除单元文件并 `daemon-reload`，删除带能力的临时二进制和临时目录，`systemctl --user list-units 'tabby-mihomo-*'` 为空，`~/.config/tabby` 和 `~/.config/systemd/user` 没有残留。

## 15. 提交计划

照主方案 §11 的规则：每项一个提交（Conventional Commits），提交前 build、`clippy -D warnings`、test 都要通过；实现记录写回本节对应的条目下；每一项都要有调用者（bin crate 不允许没用到的代码），做不到时与下一项合并，并在实现记录里说明。

**M7 托管内核**

1. `feat(core): run a managed mihomo in the background`
   - 范围：`[core]` 段与 `core` profile（保留名）、`P` 弹窗的 `托管内核` 行、`state.toml` 初始化、§5 的进程管理（systemd 临时单元 + 后备模式）、§5.2 的接上逻辑、`停止内核`、启动与失败画面。二进制取 `[core].binary`，没设置就在 `PATH` 里找 `mihomo`（第 2 项再加下载）。还没有订阅时，用内置的最小配置（只有 DIRECT，`mixed-port` 取 `settings.toml` 的默认值）。
   - 验收：选中托管内核后自动启动，七个页面都可用；`q` 后 `systemctl --user is-active <unit>` 仍为 `active`；再启动 tabby 不会起第二个进程（pid 不变）；`停止内核` 后单元不存在，页面显示 `内核未运行` 和 `r 启动`；故意写坏配置时错误页显示 journal 里的 mihomo 报错。
   - 实现记录（2026-11-06）：
     - 模块：`src/core/{mod,runner,supervisor,state,runtime,settings,files}.rs`；界面侧在 `src/app/managed.rs`（`CorePhase`、`CoreEvent`、`App::begin_core` 等）。`Runner` 是同步接口，`ManagedCore` 用 `spawn_blocking` 调用；`ensure_running` 的进度回调是同步闭包（`AsyncFn` 的 future 不满足 `Send`，spawn 不了），经 `Outbox::try_send` 发出，满了只丢一条提示。
     - `Config::open_core(data_dir)` 在有 `[core]` 段时创建 `ManagedCore`（创建 `state.toml`），`Config::profiles` 把它放进 `Profiles.core`。`P` 弹窗的顺序是：启动参数/默认地址、`托管内核`、各 profile。`--url` 与 `core` 同时给出时 `--url` 优先，且不带上托管内核的 secret。
     - `[profiles.core]` 在 `Config::load` 里报错并写出行号（按 `[profiles.core]` / `[profiles."core"]` 表头查找）；没有 `[core]` 时 `default = "core"` 报 `needs a [core] table`。
     - `App.core_phase: Option<CorePhase>`：`None` 是外部控制器；`Idle → Starting(step) → Running | Failed(err)`，设置页停止后是 `Stopped`。`start()` 在 `Idle` 时先启动内核，`Running` 后才发起 `/version` 等请求；`set_page` 在内核未就绪时不发请求，就绪后用 `load_page` 补上。`r` 在 `Failed` / `Stopped` / 内核已退出时重新拉起。
     - 内核在 tabby 之外退出：第一次 `/version` 失败后问一次 `ManagedCore::alive`，否定则 `Reconnect.exited = true`，横幅写 `内核已退出`，不再按退避重试。
     - 设置页的行改为 `App::settings()`（托管模式多一个“托管内核”组）；`Setting::ALL` 末尾是只属于托管模式的行。托管模式下 `重启内核` 走 `ManagedCore::restart`（`systemctl --user restart`，重新写配置），不再用 `POST /restart`。`升级内核`（`POST /upgrade`）暂时保留，第 2 项替换。
     - 后备模式的 `kill` 经 `Runner` 调用外部的 `kill` 程序（`unsafe_code = "forbid"`，不能直接发信号），所以 `PATH` 里要有它。判定“这个 pid 就是内核”时，`/proc/<pid>/cmdline` 的前两项里有内核路径即可（前两项是为了兼容解释器脚本包装的内核）。
     - 失败的启动会在收集完 journal 后停掉单元（`Restart=on-failure` 会一直重启，错误页看着的时候它还在后台反复失败）。
     - 手动验证（临时 `XDG_*`，内核是 MetaCubeX/mihomo v1.19.33，`[core].binary` 指向它）：systemd 模式下选中后自动启动，七个页面可用，顶栏 `mihomo v1.19.33 · 托管`；`q` 后单元仍 `active`，再启动 tabby 的 MainPID 不变；`停止内核` 后 `systemctl --user list-units 'tabby-mihomo-*' --all` 为空，页面显示 `内核未运行` / `r 启动`，`r` 重新拉起；把内核换成用坏配置启动 mihomo 的脚本，错误页显示 journal 里的 `Parse config error`。后备模式（去掉 `XDG_RUNTIME_DIR` 并让 `PATH` 里没有 `systemctl`）：进程独立成组，`q` 后仍在运行，`core.log` 有输出，设置页停止后进程消失、`state.toml` 里的 pid 清掉。
     - 本机 7890 已被别的内核占用：托管内核的默认 mixed-port 也是 7890，mihomo 只记录监听失败，控制器照常工作，页面里 Mixed 端口显示 `未启用`。端口可配置要等第 4 项。
2. `feat(core): download and update mihomo releases`
   - 范围：§6 的全部内容；设置页“托管内核”组里的路径、版本和 `升级内核`。
   - 验收：干净的数据目录里确认下载后能启动；篡改 `digest` 时拒绝并保留旧文件；已是最新时提示 `已是最新`；`[core].binary` 已设置时 `升级内核` 置灰。
   - 实现记录（2026-11-06）：
     - `src/core/install.rs`：`latest`（读 release）、`choose`（按 `/proc/cpuinfo` 的 x86-64 等级与架构选资产，只认 `mihomo-linux-amd64-v{3,2,1}-<tag>.gz` 与 `mihomo-linux-arm64-<tag>.gz`，不会误选 `-go123-` 之类的变体）、`download`（边下载边算 sha256，不符就删文件）、`unpack`、`version_of`；`ManagedCore::{latest_release, install, check_upgrade, installed_version}`。核对过 v1.19.33 的资产清单：arm64 的文件名确实是 `mihomo-linux-arm64-<tag>.gz`。
     - 没有 `digest` 的资产一律拒绝（`内核校验失败`），不退而求其次。解压出的 `mihomo.new` 要运行 `-v` 并且版本等于 release 的 `tag_name` 才会 `rename` 替换；任何一步失败，旧文件原样保留，`mihomo.gz.part` 和 `mihomo.new` 都清掉。
     - 网络：托管内核在运行时先经它的 mixed-port 访问，失败再直连；没运行时直连。reqwest 没开 `system-proxy`，`http()` 里 `no_proxy()` 后按需加 `Proxy`。校验失败不会换路再试（文件到了但不对，换路没用）。
     - `ManagedCore::binary()` 不再在 `PATH` 里找 `mihomo`：`[core].binary` 或 `<data>/core/bin/mihomo`。用系统里的 mihomo 要写 `[core].binary = "/usr/bin/mihomo"`。
     - 界面：没有内核时 `Started(Err(NoBinary { path: None }))` → 查最新 release → 错误页（`没有找到 mihomo`）上弹 `下载 mihomo <tag>？`；`y` 下载、安装并启动，`n` 留在错误页，`r` 再问。下载中转圈写 `正在下载内核… 45%`，解压和自检时写 `正在安装内核…`。release 查不到时错误页写出 GitHub 的原话（比如限流）并提示可以设 `[core].binary`。
     - 设置页的“托管内核”组现在是 `内核`（版本与路径，只读）、`升级内核`、`停止内核`；托管模式下不再列内核自己的 `升级内核`（`POST /upgrade`），外部控制器模式不变。`升级内核` 先问 GitHub：已是最新 → toast `已是最新（<tag>）`；否则问 `升级内核到 <tag>？内核会重启。`，确认后下载、替换，再 `ManagedCore::restart`。`[core].binary` 已设置时这一行的值是 `由你自己管理`，按 `Enter` 只给提示。
     - 手动验证（临时 `XDG_*`，真实的 api.github.com，直连）：数据目录里没有内核时弹出 `下载 mihomo v1.19.33？`，确认后下载 22 MB 的 `.gz`、解出 62 MB 的二进制，启动后顶栏是 `mihomo v1.19.33 · 托管`；设置页 `升级内核` 给出 `已是最新（v1.19.33）`；`[core].binary` 指向自己的二进制时这一行显示 `由你自己管理`。篡改 `digest`、`-v` 版本不符、没有摘要、限流这几种失败只在 wiremock 测试里覆盖（真实的 GitHub 不会给出篡改的摘要）。
     - 未认证的 GitHub API 每小时 60 次，开发时反复查询会被限流（本次开发中遇到一次），生产里一次安装只查一次。
3. `feat(subscriptions): import, switch and update subscriptions`
   - 范围：§7.1（自动更新除外）、§7.2 的运行配置生成（覆盖块先只含必需的键）、订阅页。
   - 验收：导入 URL（名字取自 `content-disposition`，用量与到期时间显示正确）、导入文件、导入 base64 分享链接列表（节点在代理页的 provider 里，可以测速和选择）；切换后代理页和规则页变成新订阅的内容；更新失败时旧内容保留；当前订阅不能删除。
   - 实现记录（2026-11-06）：
     - 模块：`src/core/subscription.rs`（`subscriptions.toml` 的模型、`subscription-userinfo` / `content-disposition` 解析、分享链接计数、`mihomo -t` 输出里第一条错误）、`src/core/profiles.rs`（`ManagedCore::{import_url, import_file, update, switch, remove, subscriptions}`，一把 `tokio::sync::Mutex` 串行化所有改列表的操作）、`src/core/runtime.rs::strip`（`saphyr-parser` 只定位顶层键所在的行，按行删除，其余字节原样保留；覆盖 CRLF、`---`、锚点别名、`short-id: 0123`、注释）；界面在 `src/app/subscriptions.rs`、`src/ui/subscriptions.rs`。
     - **偏离方案 §7.1 第 3 步**：实测 `mihomo -t` 不会打开 provider 文件——空文件、缺失文件、垃圾文本的包装配置都能通过。所以“是不是分享链接列表”由 tabby 自己判断：`link_count` 要求（整体 base64 解码后）至少有一行以已知协议（ss、ssr、vmess、vless、trojan、hysteria、hysteria2、hy2、tuic、anytls、socks、socks5）开头的链接；否则拒绝，并报第一次 `-t` 的错误。为此新增依赖 `base64`（0.22，本来就在 lockfile 里）。
     - 导入顺序：下载 → `-t` 检查 → （失败且是链接列表则）生成包装并再 `-t` → 确认 `strip` 能处理（否则 `订阅格式不支持`）→ 写文件（先写 provider 文件，再写 profile，均为 0600 的临时文件加 `rename`）→ 写列表。任何一步失败都不留下半成品。第一个导入的订阅自动成为当前订阅并写出 `config.yaml`；之后的不会抢占。
     - 切换：先生成新的 `config.yaml` 再写列表，随后 `PUT /configs?force=true`（`SubEvent::Reloaded`），成功后重新取 `/configs`、`/proxies` 并 `reload_visited`；没有复用 `Change::Reload`，免得弹出两条 toast。`重载配置` 在托管模式下的含义留给第 4 项。
     - 下载订阅用的 reqwest 客户端 `no_proxy()`，UA `tabby/v<版本> clash-verge Platform/linux`；错误信息用 `without_url()`，订阅地址里的 token 不会出现在 toast 或日志里。文件订阅的原文件不见了：保留旧副本，报 `原文件已不存在：<路径>`。
     - 已知局限：`mihomo -t` 会按配置里的 GEOIP / GEOSITE 规则下载 geo 数据，第一次导入这类订阅可能很慢，GitHub 不通时导入会失败（FlClash 的校验同理）。
     - 订阅页是第 8 页（`8`）。`a` 打开页脚的输入框（与过滤框共用，提示符 `+`），地址以 `http(s)://` 开头按 URL，否则按文件路径（支持 `~/`）。外部控制器模式下页面显示 `连接的是外部控制器，订阅由它自己管理` 与 `P 切换到托管内核`。
     - 顺带修了第 1 项留下的竞态：`execve` 进行中 `/proc/<pid>/cmdline` 可能是空的，刚启动的后备内核会被当成“不是内核”，启动被误报失败（并发测试时偶发）。现在 `state.toml` 记录 pid 与进程启动时间（`/proc/<pid>/stat` 第 22 项），以此识别内核，同时也能防 pid 复用。
     - 手动验证（临时 `XDG_*`，MetaCubeX/mihomo v1.19.33，本地 `http.server` 提供订阅）：导入 URL，名字取自 `filename*=UTF-8''…`（`测试`），用量 `3.0 GB / 10.0 GB · 2030-01-01 到期`，请求的 UA 为 `tabby/v0.1.0 clash-verge Platform/linux`；导入 base64 链接列表，名字取 host，代理页出现 `node-a`、`node-b`（provider 节点），可测速、可选择；垃圾 HTML 被拒绝且不留文件；切换后规则页变成另一份订阅的规则；服务端改成 500 后按 `u`，toast `更新「测试」失败：HTTP 500 …`，文件的 md5 不变；当前订阅按 `d` 提示 `先切换到其他订阅`，其他订阅按 `d` 弹出确认。结束时停掉单元，`systemctl --user list-units 'tabby-mihomo-*'` 为空。没有验证：导入文件订阅的界面操作（单元测试覆盖）、真实机场。
4. `feat(settings): persist managed core settings`
   - 范围：§7.3；§7.2 里来自 `settings.toml` 的覆盖键和 DNS 覆盖；端口项在托管模式下的提示；`重载配置` 在托管模式下的含义。
   - 验收：改 mixed-port、allow-lan、模式后停掉再启动内核，设置仍然生效；外部控制器模式下的行为不变（现有测试全部通过）。
   - 实现记录（2026-11-06）：
     - `src/core/settings.rs`：`CoreSettings`（`settings.toml`，`deny_unknown_fields`，缺省值照 §7.3）、`Persist`（设置页一次修改要写下的内容）。文件有错（未知键、`mode` / `log-level` / `tun.stack` 不在可取值里、`[dns]` 的值类型不对）会在启动前报错，写明哪个键、哪个文件，不会悄悄改回默认值。`ManagedCore` 持有 `Mutex<CoreSettings>`，`persist` 改内存并原子写回文件；`restart`、`regenerate`、启动时写 `config.yaml` 都读当前值。
     - 设置页（以及 `m`）在托管模式下改完、内核确认成功之后写入 `settings.toml`：模式、局域网连接、IPv6、内核日志级别、Mixed 端口、TUN 开关。内核已经生效而写文件失败时只 toast `已生效，但没能保存：…`，不回滚。外部控制器模式不写任何东西。
     - 端口：托管模式下 HTTP / SOCKS / Redir / TProxy 行显示 `托管内核只用 Mixed 端口`，`Enter` 只弹这句提示（`Gate::MixedOnly`）；生成配置时订阅里的这几个键本来就被删掉。
     - `重载配置` 在托管模式下问 `用当前订阅重新生成配置？`，确认后先 `regenerate`（重写 `config.yaml`）再走原来的 `PUT /configs` 与刷新，toast 仍是 `已重载配置`。外部控制器模式的问题与行为不变（有测试）。
     - **`[dns]`**：键限于 FlClash `normalProfileKeys` 那 11 个（`listen`、`ipv6`、`prefer-h3`、`enhanced-mode`、`fake-ip-filter`、`fake-ip-filter-mode`、`default-nameserver`、`nameserver`、`fallback`、`proxy-server-nameserver`、`direct-nameserver`）。FlClash 是逐键覆盖，所以不是整段替换：`runtime::edit` 在订阅自己的块状 `dns:` 里删掉被覆盖的子键（连同其多行值），在该段末尾按原缩进补上新值，其余子键、注释、缩进都不动（CRLF 的文件补出的行也用 CRLF）。订阅没有 `dns`、或它是 `{…}` / 空值时，整段由 tabby 另写一个 `"dns": {"enable": true, …}`（此时订阅里的 flow 写法的 `dns` 会被丢掉，因为没法在字节层面合并）。
     - 本项没有 UI 去编辑 `[dns]`，手改 `settings.toml`，下次启动内核生效。
     - 手动验证（临时 `XDG_*`，v1.19.33）：`settings.toml` 里写 `[dns] nameserver = ["1.1.1.1"]`，在设置页把 Mixed 端口改成 17891、打开局域网连接、`m` 切到 GLOBAL，文件随之变成 `mixed-port = 17891`、`allow-lan = true`、`mode = "global"`；停止内核再按 `r` 启动，设置页仍是 GLOBAL / 开 / 17891，`config.yaml` 末尾有 `"dns": {"enable":true,"nameserver":["1.1.1.1"]}`。本机 7890 被别的内核占着时托管内核的默认 Mixed 端口显示 `未启用`，改成 17891 后正常。
5. `feat(core): authorize tun with setcap`
   - 范围：§8。
   - 验收（实测前征得用户同意）：没有 polkit agent 时走到 sudo，输入密码后 TUN 开启，`ip link` 能看到 TUN 设备，经它访问正常；取消（126）时 TUN 保持关闭；替换二进制后自动关掉 TUN 并提示；nosuid 分区上提前报错。同时确认 R9。
   - 实现记录（2026-11-06）：
     - `src/core/privilege.rs`：`ManagedCore::{tun_authorized, nosuid_mount, authorize_graphical, authorize_terminal, finish_authorization, take_tun_dropped}`。命令固定为 `pkexec /usr/bin/setcap cap_net_admin,cap_net_bind_service=+ep <bin>` 与 `sudo setcap …`（参数有测试）；退出码 0 继续、126 取消、127 或没有 `pkexec` 走终端，其余按 `setcap` 的失败报 stderr。`Runner` 增加 `run_interactive`（继承终端的 stdio）。授权后要 `getcap` 确认能力真的在，再 `restart`（文件能力在 `execve` 时生效），然后才 `PATCH {"tun":{"enable":true}}`，随后走原来的“修改后写进 `settings.toml`”。
     - nosuid：读 `/proc/self/mountinfo`（解 `\040` 之类的八进制转义），取包含二进制的最内层挂载，同一路径取后挂的；`nosuid` 时在弹确认框之前就 toast `内核所在分区（…）以 nosuid 挂载，无法授权，请在 [core].binary 指定其他位置`。这台机器上 `/tmp` 和 `/run/media/xfy/Plextor512` 都是 nosuid。
     - 终端交接在 `src/event.rs`：`App` 只记下“要终端”（`take_suspend`），主循环在两轮之间丢掉 `EventStream`（否则它会和 sudo 抢键盘），`ratatui::restore()`、关鼠标，在普通屏幕上打一行提示并运行 `sudo`，结束后 `ratatui::init()`、开鼠标、`clear` 并重置 `Shadow`，再 `App::finish_terminal`。
     - 丢失能力（R2）：每次写 `config.yaml`（启动、重启、升级后重启）前，若 `settings.toml` 里 TUN 是开的而 `getcap` 看不到 `cap_net_admin`，就把它关掉并写回，`take_tun_dropped` 让界面弹一次 `内核已更新，TUN 需要重新授权`。授权状态（`App.tun_authorized`）在连上、重启、升级后重新查。
     - 附带改动：toast 原来一行、最宽 50 列，超出被截断（上面的 nosuid 提示和订阅更新失败的原因都被截掉了），现在按宽度折行，最多 3 行，再多以 `…` 结尾。
     - 手动验证（没有动真实的权限和路由）：(a) nosuid：二进制在 `/tmp`（nosuid）时，设置页 TUN 行按 `Enter` 直接弹出 nosuid 提示，没有对话框；(b) 终端交接：用 `PATH` 里的假 `pkexec`（退出码 127）、假 `sudo`（读一行再 `touch` 标记）、假 `getcap`，确认框 `y` 之后屏幕切回普通终端并显示提示与假 sudo 的口令提示，输入的字符进了 sudo 而不是 tabby，回车后界面恢复，内核被重启，`PATCH tun.enable` 发出（无权限的 mihomo 随后报 `operation not permitted`，符合预期）。**没有验证**：真实的 `pkexec` / `sudo` / `setcap`、TUN 设备出现与经它访问、取消（126）在真实 polkit 上的表现、R9（文件能力在 `systemd --user` 单元里是否生效）；这几项要改动本机路由或需要口令，按方案要先征得用户同意，等用户确认后再做。
6. `feat(subscriptions): auto-update subscriptions`
   - 范围：§7.1 的自动更新，订阅页的开关和间隔显示。
   - 验收：用 `start_paused` 的时钟测到期判断；实测把间隔改成 1 分钟，本地 http server 收到请求，当前订阅更新后配置被重载。
   - 实现记录（2026-11-06）：
     - 到期判断是纯函数 `Store::due(now)`（`src/core/subscription.rs`）：只看 URL 订阅，`auto_update` 开着，`updated_at + interval_hours×3600 <= now`；`interval_hours` 为 0 当 1，从没更新过的算到期。文件订阅不自动更新（它是用户的文件，可能写到一半），只在 `u` 时重新读取。测试直接给数字，没有用 `start_paused`：判断不碰时钟，`App::on_tick(now)` 的 `now` 本来就是参数，测试里传 `Instant::now() + …` 即可，比暂停运行时的时间更直接。
     - `App::auto_update_due`（`src/app/subscriptions.rs`）挂在 `on_tick` 上，每 60 秒看一次内存里的列表（列表还没读出来就下个 tick 再看），到期的走 `core.update`，与手动更新同一条路。成功不弹 toast（`Work::AutoUpdate`），当前订阅更新后照常重新生成配置并 `PUT /configs`；失败弹 `更新「名字」失败：原因`，并且 30 分钟内不再自动重试同一个订阅，免得服务器挂了每分钟弹一次。
     - 订阅页：`t` 开关当前 URL 订阅的自动更新（写 `subscriptions.toml`；文件订阅提示 `文件订阅不自动更新，按 u 重新读取`），每行多一列：`24h`（间隔）、`关`（橙色）、`—`（文件）；宽度不够时这一列最先让出。**间隔本身没有界面可改**，要改就编辑 `subscriptions.toml` 的 `interval_hours`（方案只要求显示）。
     - 手动验证（临时 `XDG_*`，v1.19.33，本地 `http.server`）：导入 URL 订阅后退出，把 `subscriptions.toml` 里的 `updated_at` 改成 25 小时前，再启动 tabby：6 秒内服务器收到 `GET /cfg`（UA `tabby/v0.1.0 clash-verge Platform/linux`），`updated_at` 变成当前时间，没有 toast，订阅页那一行显示 `刚刚  24h`，内核日志里有重新加载。没有真的等一分钟（启动后第一次检查是立即的，之后每 60 秒；间隔逻辑由测试覆盖）。
7. `feat(core): start the managed core at login`
   - 范围：§9.1。
   - 验收：开启后单元文件存在并已 enable，`systemctl --user restart default.target` 之后内核在运行；关闭后单元文件不存在；后备模式下开关置灰。
   - 实现记录（2026-11-06）：
     - `src/core/autostart.rs`：`ManagedCore::set_login_start(on)`。开：写 `<config_dir>/systemd/user/<unit>.service`（`ExecStart` 与 §5.1 的 `systemd-run` 同一条命令，每个词加双引号并转义 `\`、`"`、`%`；`Restart=on-failure`、`RestartSec=2`、`WantedBy=default.target`），然后 `daemon-reload`、`enable`。关：`disable`、删文件、`daemon-reload`，正在跑的内核不动。有单元文件时 `launch()` 改用 `systemctl --user start <unit>`，不再 `systemd-run`（§5.1）。开关状态就是“单元文件在不在”，没有另存。后备模式（没有 systemd 用户管理器）返回 `CoreError::NeedsSystemd`，设置页该行置灰并写 `需要 systemd`。
     - **实机发现并改正的顺序问题**：先 `daemon-reload`+`enable` 再换单元会失败，`Failed to enable unit: Unit …/transient/…service is transient or generated`——临时单元还加载着，同名的单元文件 enable 不了。所以正确顺序是：写文件 → 停掉临时单元 → `daemon-reload` → `enable` → `start` → 等控制器就绪（内核中断约 1 秒，方案本来就写了会停再起）。测试按这个顺序断言。
     - **顺带的修正**：开机登录时是 systemd 直接拉起内核，没有 tabby 去重新生成 `config.yaml`，所以之前改的设置（端口、模式、DNS、TUN 等）只写进 `settings.toml` 的话登录后不生效。`ManagedCore::persist` 现在在 `config.yaml` 已存在时顺带重新生成它（还没跑过内核就不写；写之前先放开设置的锁，避免和 `write_config_for` 自己取锁死锁）。
     - 设置页（托管内核组，`升级内核` 与 `停止内核` 之间）新增 `登录时启动` 开关，`Enter` 切换；状态在内核起来后读一次（`App.login_start`、`CoreEvent::LoginStart`），切换后 toast `内核会在登录时启动` / `内核不再在登录时启动`。`Setting::ALL` 变成 19 项。
     - 测试：单元文件的完整内容、开/关的 `systemctl` 调用顺序、关两次不报错、后备模式不写任何文件、有单元文件时启动走 `systemctl start` 而不是 `systemd-run`、设置变更进入 `config.yaml`、设置页的开关与置灰。测试的单元目录是临时目录（`core.unit_dir`），不会写到用户的 `~/.config/systemd/user`。
     - 手动验证（真 systemd 用户管理器，临时 `XDG_*`，把临时 `XDG_CONFIG_HOME/systemd` 软链到 `~/.config/systemd` 让管理器找得到单元；`~/.config/tabby` 没碰）：设置页 `登录时启动` 开 → 单元文件在、`UnitFileState=enabled`、`FragmentPath` 变成文件、内核换了新 PID 且 tabby 显示 `● 开`；`systemd-analyze --user verify` 通过；`systemctl --user stop` 内核后 `systemctl --user restart default.target`，内核自己起来了（`default.target` 没有任何反向依赖，restart 不会停掉用户自己的 frpc、rclone、pipewire-pulse，前后 PID 不变）；再关 → 文件和 `default.target.wants` 里的链接都没了，内核仍在运行。结束后 `~/.config/systemd/user` 里没有 tabby 的东西，临时单元已停。**没有验证**：真正的注销/登录（只用 `restart default.target` 代替）。
8. `feat(core): set system proxy on gnome and kde`
   - 范围：§9.2。
   - 验收：用记录参数的 `Runner` 测 gsettings 和 kwriteconfig 的参数，以及关闭时的恢复；在 Hyprland 上开关置灰。没有 GNOME / KDE 环境时不做实机验证，在实现记录里写明。
   - 实现记录（2026-11-06）：
     - `src/core/sysproxy.rs`：`Desktop::detect(XDG_CURRENT_DESKTOP)`（冒号分隔的各项里任一项含 `kde` → KDE；含 `gnome`/`mate`/`cinnamon` → GNOME 系；其余如 Hyprland、sway 为不支持）。`ManagedCore::set_system_proxy(on, port)`：GNOME 系先 `gsettings get` 记下原来的 `mode` 与 `ignore-hosts`，再给 `org.gnome.system.proxy.{http,https,socks}` 设 `host`/`port`，设 `ignore-hosts`（localhost、127.0.0.0/8、192.168.0.0/16、10.0.0.0/8、172.16.0.0/12、::1、*.local），**最后**才把 `mode` 设为 `manual`（中途失败不会留下一个只设了一半就生效的代理）。KDE 用 `kreadconfig` 记下 `ProxyType`/`NoProxyFor`，再用 `kwriteconfig6`（`kwriteconfig6 --version` 起不来就换 `kwriteconfig5`）写 `kioslaverc` 的 `[Proxy Settings]`：`httpProxy`/`httpsProxy`（`http://127.0.0.1 <port>`，KDE 的写法是主机和端口之间一个空格）、`socksProxy`、`NoProxyFor`，最后 `ProxyType=1`，再用 `dbus-send` 发 `reparseSlaveConfiguration` 让运行中的 KDE 程序重读（尽力而为，失败只记日志）。原来的值存在数据目录的 `system-proxy.toml`；关闭时按它设回去，再删文件；已经开着时再开（端口变了）沿用第一次记下的原值，不把 tabby 自己写的当原值。
     - 设置页（托管内核组，`登录时启动` 与 `停止内核` 之间）新增 `系统代理`，端口取内核**当前报告**的 Mixed 端口；Mixed 没启用（0）时 toast `Mixed 端口没有启用`。不支持的桌面置灰并写 `当前桌面不支持系统代理`。`Setting::ALL` 变成 20 项。
     - 停止内核（设置页 `停止内核`）先恢复系统代理再停；恢复失败只记日志，不拦着内核停（行上仍显示开，可再关）。**重启/升级内核不恢复**：端口没变，代理仍然有效。改 Mixed 端口时，代理开着就跟着指向新端口（方案里没有，但不跟的话代理会悄悄指向已经关掉的端口）；端口改成 0 则恢复。
     - R6：tabby 启动时（还没启动内核之前）若 `system-proxy.toml` 在而内核没在运行，弹提示 `上次内核退出时系统代理没有恢复，仍指向 127.0.0.1:<port>；内核已重新启动，不需要时在设置页关闭系统代理`。
     - 测试：`Runner` 记录的完整 `gsettings` 参数序列（开、关、改端口只读一次原值）、gsettings 失败时报错且不留状态文件、KDE 的 `kwriteconfig6` 参数序列与恢复、没有 `kwriteconfig6` 时用 5、不支持的桌面一条命令都不跑、悬空检测；App 层：设置页行的开/关、Hyprland 置灰、停止前先恢复、端口跟随、启动时的悬空提示。
     - 手动验证（本机是 Hyprland，没有 GNOME / KDE 桌面，但命令可以真跑）：GNOME 用真 `gsettings`，环境里设 `GSETTINGS_BACKEND=memory`（不碰用户的 dconf；PATH 上放一个记录参数的包装脚本再转给真 `gsettings`）：开 → 十条命令全部成功，`system-proxy.toml` 记下 `'none'` 与原 `ignore-hosts`；改 Mixed 端口 → 三个 `port` 都改成新端口；停止内核 → 先 `mode 'none'`、`ignore-hosts` 设回原值，状态文件删除，内核停。KDE 用真 `kwriteconfig6`/`kreadconfig6`，临时 `XDG_CONFIG_HOME` 里预先放好 `ProxyType=2`、`NoProxyFor=foo.example`：开 → `kioslaverc` 里是手动代理和端口；关 → 回到 `ProxyType=2`、`NoProxyFor=foo.example`；开着时退出 tabby、停掉内核再启动 → 弹出悬空提示。Hyprland（`XDG_CURRENT_DESKTOP=Hyprland`）：行置灰，Enter 弹 `当前桌面不支持系统代理`。用户真实的 dconf（`gsettings get … mode` 仍是 `'none'`）和 `~/.config` 都没动。**没有验证**：真正的 GNOME / KDE 桌面是否读到这些值（尤其 KDE 的 `reparseSlaveConfiguration` 信号，验证时没有会话总线）；MATE 的代理 schema 是 `org.mate.system.proxy`，按方案仍写 `org.gnome.system.proxy`，在 MATE 上可能不生效。
9. `feat(subscriptions): decrypt age-encrypted subscriptions`
   - 范围：§7.1 第 1 步；订阅页导入时输入密钥，密钥存进 `subscriptions.toml`（0600）。
   - 验收：用 `age-keygen` 生成的密钥加密的测试订阅可以导入和更新；密钥错误时报错且不留下半成品文件。
   - 实现记录（2026-11-06）：
     - `src/core/encrypted.rs`：`is_encrypted`（二进制以 `age-encryption.org/v1` 开头，ASCII 封装以 `-----BEGIN AGE ENCRYPTED FILE-----` 开头，前面的空白不算；方案只写了前者，`age -a` 的输出很常见，`age` 的 `armor` 特性几乎免费，所以两种都收）、`key_line`（取密钥那一行：整份 `age-keygen` 输出连同 `# created`/`# public key` 注释粘进来也行；公钥 `age1…` 不是私钥）、`decrypt`（`age::decrypt`，错误分成 `Fault::{NotAKey, WrongKey, Damaged}`）。只支持 X25519 私钥，不支持口令（scrypt）加密和 SSH 密钥，那些不在方案里。依赖 `age 0.12.1`（特性 `armor`），没有引入 OpenSSL。
     - 流水线（`src/core/profiles.rs`）：下载和读文件改成取字节（`response.bytes()`、`fs::read`），因为密文不是 UTF-8；`plain()` 在 `prepare`/`commit` **之前**解密，所以密钥不对时什么文件都没写（测试比较失败前后核心目录里的所有文件）。解密出来的内容照常走 `-t` 检查和分享链接包装；校验不过同样拒绝。`import_url`/`import_file` 多一个 `age_key: Option<&str>` 参数；订阅记录 `age_key`（可选，写进 `subscriptions.toml`，该文件本来就是 0600），`update` 用记下的密钥，所以自动更新不会再问。更新时内容不再加密了就把密钥清掉；服务端换了密钥则更新失败，旧内容原样保留。
     - 订阅页：导入遇到加密订阅（`AgeKeyNeeded`）时，底栏的输入框变成密钥输入：提示 `订阅已加密：输入 age 私钥`，输入的字符显示成 `*`（不明文显示私钥），`Enter 解密导入`、`Esc` 取消（取消不留任何东西）。密钥不对（`WrongKey`/`NotAKey`）弹 `导入失败：age 密钥打不开这份订阅` 等并重新问一次，不用重新输入地址。重试会重新下载一次订阅（密钥没有和下载分开）。
     - **已知局限**：密钥以明文存在 `subscriptions.toml`（0600），与 `[core]` 的数据目录同权限，没有加密存放；更换密钥要删除订阅重新导入（订阅页没有改密钥的入口）。
     - 测试：两种格式、错误/不是密钥/被截断的文件各自的 `Fault`、整份密钥文件取密钥；导入时无密钥 / 别人的密钥 / 不是密钥都不留文件，用对的密钥才导入且内核拿到的是明文、`subscriptions.toml` 是 0600；更新用已存的密钥（含 ASCII 封装）、换密钥后更新失败且旧内容保留、不再加密后清掉密钥；加密文件导入；解密后不是订阅时拒绝；订阅页的提示、遮盖、错密钥重问、`Esc` 取消。
     - 手动验证：本机没装 `age`，用 `go install filippo.io/age/cmd/...` 装了参考实现的 `age` 和 `age-keygen`，用它们生成密钥并加密 `second.yaml`（二进制和 `-a` 两种），本地 `python3 -m http.server` 提供：订阅页输入地址 → 出现密钥提示，输入显示成 `*`；先输另一把密钥 → 报错并再问，`profiles/` 里没有文件、`subscriptions.toml` 不存在；再输正确密钥 → 导入，`profiles/<id>.yaml` 是明文，`subscriptions.toml` 权限 0600 且带 `age_key`；ASCII 封装的同样能导入；`u` 更新不再问密钥，服务端收到请求，toast `已更新`。
10. `docs: record M7 managed core decisions`
    - README 增加托管内核一节（启用方式、数据目录、TUN 授权、自启、局限）；AGENTS.md 更新项目概述、目录表和数据目录约定；本文件状态改为已完成。
    - 实现记录（2026-11-06）：
      - README：特性里改成八个页面并加一条托管内核；新增 `## 托管内核` 一节（`[core]` 启用与 `binary`、下载与校验、数据目录与文件权限、systemd 单元与后备进程、订阅页的按键与自动更新、age、设置页的托管内核组、TUN 授权流程与 `nosuid`、登录时启动、系统代理、已知局限与哪些验证过哪些没有）；页面表加第 8 页和设置页的托管内核行；按键表 `1`–`8` 并加订阅页一行。
      - AGENTS.md：项目概述改成八个页面并写明托管内核；数据流里加托管内核的一段（`ManagedCore`、`Runner`、`CoreEvent`/`SubEvent`、`lend_terminal`）；目录表加 `src/core/`、`src/app/`、`ui/subscriptions`；数据目录与 0600 约定；新增依赖；托管内核手动验证的规矩（临时 `XDG_*`、清理单元、不 `tmux kill-server`、`GSETTINGS_BACKEND=memory`、TUN 等先征得同意）；测试基线 391 passed, 1 ignored，以及 `core::testing` 的替身用法。
      - 本文件状态改为已完成，并在状态里列出没有验证的项：真实的 `pkexec` / `sudo setcap`、TUN 设备与路由（R8/R9，需要用户同意后才做）、GNOME / KDE 桌面本身、注销再登录。
      - 实施中偏离方案的地方，各项记录里都写了原因：`mihomo -t` 不打开 provider 文件，分享链接由 tabby 自己识别（第 3 项）；订阅的 ASCII 封装 age 文件也收（第 9 项）；改 Mixed 端口时系统代理跟着改（第 8 项）；`persist` 顺带重新生成 `config.yaml`（第 7 项）；到期判断不用 `start_paused`（第 6 项）。

**M8 补全 M7 留下的界面项**

M7 的两处“没有界面可改”：订阅的自动更新间隔和 age 私钥只能手改 `subscriptions.toml`，`settings.toml` 的 `[dns]` 只能手改文件、下次启动才生效。M8 把它们做成界面。范围由用户在 2026-11-09 选定，TUN 的真机验证不在其中。

11. `feat(subscriptions): rename, set the interval and change the age key`
    - 范围：订阅页 `e` 改名、`i` 改自动更新间隔、`K` 更换 age 私钥。
    - 验收：改名与间隔写进 `subscriptions.toml` 且不碰任何订阅文件和 `config.yaml`；间隔只收数字，0 和超过 8760 的值留着输入框并提示；文件订阅按 `i` 提示它不自动更新；没有加密的订阅按 `K` 提示没有加密；新私钥打不开订阅时旧私钥和旧内容都保留，打得开才保存并（订阅在用时）让内核重载。
    - 实现记录（2026-11-09）：
      - 订阅页底栏原来有两个用途（过滤、导入）加一个导入时的私钥框，现在统一成 `SubscriptionsView.ask: Ask`（`Import`、`ImportKey(来源)`、`Name(id)`、`Interval(id)`、`Key(id)`），`Ask::prompt()` 给出提示符、按键说明、占位字和是否按密码显示（`Prompt`）；`App::subscription_prompt()` 取代 `adding_subscription` / `asking_age_key`，页脚只认它。`e` 与 `i` 打开时输入框里已经是现在的名字和间隔。
      - `ManagedCore::{rename, set_interval, set_age_key}`。`set_age_key` 就是用给定私钥做一次 `update`（`update_with(id, Some(key))`）：私钥是否打得开用真实的下载和解密来回答，打不开时走与更新相同的失败路径，什么都不留下；这样不需要另写一套“试一试私钥”的逻辑。代价是每次更换私钥多一次网络请求。
      - 改名只改列表里的名字：文件按 id 命名，分享链接包装里的 provider 名仍是导入时的名字，下次更新时才随新名字重新生成，两者都是有效配置。名字不要求唯一。
      - `K` 要求订阅记有 `age_key`：没有记的订阅从没加密过。更换后订阅若已不再加密，`update` 的既有规则会把私钥清掉。
      - 手动验证（真 mihomo v1.19.33，临时 `XDG_*`，托管内核）：导入文件订阅后 `e` 改名、`i` 与 `K` 的提示都出现；`K` 的成功路径只由测试覆盖（没有加密的真实订阅服务）。
12. `feat(settings): edit the managed core's dns overrides`
    - 范围：设置页托管内核组新增 `DNS 覆盖`，打开弹窗编辑 `[dns]` 的 11 个键。
    - 验收：开关和固定取值逐项切换并以“跟随订阅”结束；文本和列表可输入；内核不接受的值被拒绝并给出它的原话，`settings.toml` 与 `config.yaml` 不变；接受的值写入后，关闭弹窗时内核重载一次。
    - 实现记录（2026-11-09）：
      - **先校验再保存**：`ManagedCore::set_dns` 用新的设置渲染出完整配置，交给 `mihomo -t` 检查，通过才写 `settings.toml` 并重写 `config.yaml`。不这样做的话，写进去的坏值会让下次启动内核失败（`mihomo -t` 对订阅的检查同理）。实测（v1.19.33）它会拒绝：不认识的 `nameserver` 协议（`DNS NameServer[0] unsupport scheme: xyz`）、格式错误的地址、未知的 `enhanced-mode` / `fake-ip-filter-mode`（`invalid mode`）、不是纯 IP 的 `default-nameserver`；退出码 1，错误在日志的 `level=error` 行，由既有的 `first_error` 取出。它不会拒绝的：`listen` 写成无效地址（`-t` 不绑定端口），所以 `listen` 的写错要到重载或启动时才暴露。
      - 弹窗（`Overlay::Dns`，`src/app/dns.rs`、`src/ui/components/dns.rs`）按 `DnsKind` 决定 `Enter` 的行为：`Switch`（`ipv6`、`prefer-h3`）与 `Choice`（`enhanced-mode`：fake-ip / redir-host；`fake-ip-filter-mode`：blacklist / whitelist / rule）依次切换并以“跟随订阅”结束；`Text`（`listen`）和 `List`（其余六项，逗号、空格或全角逗号分隔）打开输入框，留空即恢复跟随订阅，没有改动就不发校验。值写在文件里而不在内存快照里：弹窗每次绘制读 `ManagedCore::settings()`，没有第二份状态要同步。
      - 校验在后台进行（`CoreEvent::Dns`），期间标题栏写 `校验中…`，再按 `Enter` 被忽略。关闭弹窗时有修改就走 `Change::Reload`（与 `重载配置` 同一路径：`PUT /configs`，成功弹 `已重载配置`），所以连续改几项只重载一次；校验还在进行时关掉弹窗，结果回来后再重载。
      - 设置页的 `DNS 覆盖` 行显示“跟随订阅”或“N 项已覆盖”。`Setting::ALL` 变成 21 项，托管内核组 6 行。
      - 手动验证（真 mihomo v1.19.33，临时 `XDG_*`，tmux 100×30）：打开弹窗，`ipv6` 切到开；`nameserver` 输入 `xyz://bad` 被拒绝，toast 为 `内核不接受 nameserver：DNS NameServer[0] unsupport scheme: xyz`，该行仍是“跟随订阅”；输入 `tls://1.1.1.1, 8.8.8.8` 被接受，`settings.toml` 的 `[dns]` 与 `config.yaml` 末尾的 `"dns": {"enable":true,"ipv6":true,"nameserver":["tls://1.1.1.1","8.8.8.8"]}` 一致，`Esc` 关闭后 toast `已重载配置`。80×24、60×20、50×15 下弹窗都画得下（宽度不够时去掉键名列）。结束后单元已停，临时目录已删。
      - 没有做：弹窗没有鼠标点选（滚轮和点击背景关闭走通用路径）；`[dns]` 的其他键（`nameserver-policy`、`hosts` 等）仍不能覆盖，范围照 FlClash 的 `normalProfileKeys`。

**M9 随包内核与发布包**

M7 的内核只有两种来源：`[core].binary`，或 tabby 下载。2026-11-09 用户确定 tabby 用 MIT（`chore: license under mit`），并要求按“随包附带 mihomo”的做法落地：发行版的包依赖系统的 `mihomo`，自己的发布包可以带一份内核。FlClash 的做法（本机 `flclash-bin` 0.9.3：`/usr/lib/flclash/FlClashCore`，一个 72 MB 的 Go 程序，经 Unix socket 与界面通信，TUN 由特权的 `FlClashHelperService` 拉起）也是把内核当作包里的独立程序，而不是编进界面。tabby 不把 mihomo 编进自己（`include_bytes!`）：那样就成了含 GPL-3.0 代码的整体；每次运行解压出来的文件也留不住 `setcap`。

13. `feat(core): run a mihomo found on path`
    - 范围：没有 `[core].binary`、数据目录里也没有内核时，用 `PATH` 里的 `mihomo`。
    - 实现记录（2026-11-09）：`ManagedCore.search_path`（`open()` 取 `$PATH`；`with()` 和测试里是 `None`，测试不受跑测试的机器上有没有 `mihomo` 影响）。`on_path()` 取第一个可执行的普通文件，跳过相对路径的目录（它们指向 tabby 启动时所在的目录，不是安装位置）。`binary_path()` 的顺序：`[core].binary` → `bin/mihomo`（存在时）→ `PATH` → `bin/mihomo`（下载目标）。`PATH` 里的内核和 `[core].binary` 一样算“用户自己的”（`is_user_binary`）：`升级内核` 置灰并写 `由你自己管理`，因为它属于系统包，tabby 下载的新内核会放进数据目录并从此盖过它，与用户装包的意图不符。`NoBinary { path: None }` 的含义随之变成“没下载，`PATH` 里也没有”，下载询问的流程不变。
    - 测试：跳过不可执行的文件、取第一个；数据目录里的内核优先于 `PATH`；从当前目录出发确实能找到内核的相对路径条目也不查。
14. `feat(core): seed the kernel from the one shipped with tabby`
    - 范围：发布包把内核放在 `<prefix>/lib/tabby/mihomo`（`<prefix>/bin/tabby` 旁边，FHS 的位置；不认 `bin/` 里 tabby 的同目录，否则 `/usr/bin/tabby` 会把发行版的 `/usr/bin/mihomo` 当成随包内核）。
    - 实现记录（2026-11-09）：`ManagedCore.shipped`（`open()` 由 `current_exe()` 推出；Linux 上它已解开符号链接）。随包内核不直接运行，而是在 `ensure_running` 真要启动内核时、以及 `restart` 时（`seed()`）复制到 `bin/mihomo`：安装目录通常属于 root，tabby 不能升级它，包更新会抹掉 `setcap`；复制到数据目录后，下载升级、`setcap`、`nosuid` 检查都照旧作用在这一份上。旁边的 `bin/mihomo.shipped` 记下复制时随包内核的大小和修改时间（不读整个 60 MB 文件）；随包内核变了（tabby 更新了）就再复制一次，没变就不碰（那份可能已经授权过 TUN）。`bin/mihomo` 存在而没有记录的，是下载来的，不覆盖；`install()` 成功后删掉记录，所以下载过的内核以后也不会被随包内核覆盖。`[core].binary` 存在时不复制。复制走 `mihomo.new` 再 `rename`，在 `spawn_blocking` 里做。重新复制同样会让 `setcap` 失效，由既有的 TUN 降级提示处理（§8）。
    - 测试：第一次复制且是 0755；同一份随包内核不再复制（复制后的文件保持原样）；换了随包内核再复制；早先下载的内核不被覆盖；在随包复制品上下载升级之后，换了随包内核也不覆盖；有 `[core].binary` 时不复制。
15. `build: package releases with and without mihomo`
    - 范围：`scripts/dist.sh`（`make dist`，`TARGET=<三元组>` 交叉），`packaging/mihomo.env`（随包版本与两种架构的 sha256），`packaging/about.{toml,hbs}`（`cargo-about` 的许可证清单）。
    - 实现记录（2026-11-09）：
      - 产物（`dist/`）：`tabby-<版本>-<三元组>.tar.gz`、`…-with-mihomo.tar.gz`、`mihomo-<tag>-source.tar.gz`、`SHA256SUMS`。包里是一个和安装前缀同样结构的目录：`bin/tabby`、`share/doc/tabby/README.md`、`share/licenses/tabby/{LICENSE,THIRD-PARTY-LICENSES}`；`with-mihomo` 另有 `lib/tabby/mihomo` 和 `share/licenses/tabby/mihomo/{LICENSE,SOURCE}`（GPL-3.0 全文取自源码包，`SOURCE` 写明版本、原始文件名、未修改、源码包名与上游地址）。
      - 内核的 sha256 写死在仓库里，而不是在构建时信任 GitHub API 的 `digest`；不符就删掉缓存并失败。amd64 用 `v1` 构建（运行时下载按 CPU 选级别，随包的一份要在任何 x86-64 上都能运行）。下载缓存在 `target/dist-cache/`。
      - 源码：GitHub 的 tag 归档。GPL-3.0 §6 要求提供对应源码，只给上游链接要依赖上游一直保留，所以源码包和发布包放在一起发布。归档不含 Go 模块依赖的源码（未 `go mod vendor`），这是发行版常见的做法，没有做得更多。
      - `THIRD-PARTY-LICENSES`：`cargo about generate --locked --fail --target <三元组>`（不含 dev 依赖；`A OR B` 取 `accepted` 里排前面的），纯文本模板，用 `{{{…}}}` 免得许可证里的引号被转成 HTML 实体。依赖里没有只能选 GPL/LGPL 的（`Apache-2.0 OR GPL-2.0-only` 之类都选到前者），`MPL-2.0` 只是文件级的 copyleft，原样附上许可证即可。
      - 可重复：`tar --sort=name --owner=0 --group=0 --numeric-owner --mtime=@<最后一次提交的时间>`，再 `gzip -n`。文件时间固定也是随包内核“变没变”的依据：两个 tabby 版本带同一个内核时大小相同而时间不同，会多复制一次，但不会漏掉一次。
      - 实测（x86_64）：`make dist` 产出三个包；`lib/tabby/mihomo -v` 是 `Mihomo Meta v1.19.33 linux amd64`；连跑两次 `SHA256SUMS` 相同；THIRD-PARTY-LICENSES 184 段，没有 HTML 实体。把 `with-mihomo` 包解到临时前缀，临时 `XDG_*`、`[core]`、Mixed 17890：启动后没有下载询问，`bin/mihomo` 与随包内核逐字节相同，`mihomo.shipped` 是 `62079102 <时间>`，systemd 单元的 `ExecStart` 是数据目录里的那份，设置页 `升级内核` 可用。再把内核挪进一个只在 `PATH` 里的目录、删掉数据目录的 `bin/`：内核行显示 `PATH` 里的路径，`升级内核` 显示 `由你自己管理`，单元运行的是它。之后单元已停，临时目录已删。
      - 没有做：aarch64 的包（本机没有交叉工具链，脚本的分支和 sha256 已备好）；发行版的包（PKGBUILD 等）和 CI。
16. `docs: record M9 shipped kernel decisions`
    - README：安装一节加发布包与解压方式；托管内核一节写内核的查找顺序；开发一节写 `make dist`；许可证一节写 mihomo 与依赖的许可证位置。AGENTS.md：目录表、命令、测试基线（405 passed, 1 ignored）。
17. `feat(subscriptions): log why an import or update failed`
    - 起因：用户导入 `yun7.de` 的订阅一直失败，界面只有一闪而过的 toast，日志里什么也没有。实测订阅本身没问题（`mihomo -t` 通过），是下载经 FlClash 的 TUN 时快时慢，有一次 90 秒只收到 8 KB，而当时的客户端总时限是 60 秒。
    - 实现记录（2026-11-09）：`finish_subscription` 失败时 `tracing::warn!`，带 `work`（import / update / auto-update / switch / …）和对象：导入记 `loggable(source)`（URL 只留 scheme、主机、端口，token 在路径或 query 里都不记；文件路径原样），其余记 `名字 (id)`。`AgeKeyNeeded` 是在要密钥，不算失败、不记。
18. `feat(core): give up a subscription download when it goes quiet, and retry it`
    - 实现记录（2026-11-09）：去掉 `reqwest` 的 60 秒总时限，保留 10 秒连接时限；等应答和每两块数据之间各自套 `tokio::time::timeout(FETCH_IDLE)`。`fetch_once` 返回 `Failed::Again` / `Failed::ForGood`：构造请求失败（地址无效）和 408/429 以外的 4xx 不重试。间隔与时限放进 `Timing`（`fetch_idle`、`fetch_pause`），测试里改短。测试用一个线程里的假服务器分四块慢慢发：总时长超过时限但每块间隔短于时限的能下完、只请求一次；发一块后不再发的三次都放弃；503 两次后成功、404 只请求一次。
19. `feat(subscriptions): show how much a download got and how fast`
    - 实现记录（2026-11-09）：`import_url` / `update` / `set_age_key` 多一个 `progress: impl Fn(Progress)`；`Progress { attempt, answered, received, total, done }`，接收中最多每 100 ms 报一次，开始、应答、收完各报一次。App 侧 `report()` 用 `Outbox::try_send`（通道满就丢，下一次会更新），`SubscriptionsView.transfers` 按 `Fetching::{Import, Subscription(id)}` 存 `Transfer`；完成（`SubEvent::Done`）时删除。速度取最近 2 秒（`RATE_WINDOW`）的增量，应答之前的等待不计，应答后不足 0.5 秒不显示，断流时逐渐降到 0，换一次尝试重新计。导入显示在标题栏右侧，更新显示在那一行的用量列（有下载时这一列让给进度）。
20. `feat(settings): choose how subscriptions are downloaded`
    - 实现记录（2026-11-09）：`Setting::SubscriptionDownload`（托管内核组，`DNS 覆盖` 之后）。`Enter` 直连 → 经托管内核 → 弹框输入代理 → 直连；框里预填上次的代理，没有就是 `http://127.0.0.1:7890`。设置页的输入框从“只有端口”改成 `Field::{Port, Proxy}`：端口只收数字，代理什么都收；代理的框占满这一行剩下的宽度。写入走 `ManagedCore::persist(Persist::SubscriptionDownload)`。`ManagedCore.http` 仍是直连的客户端，经代理时每次下载临时建一个（`subscription_http(Some(proxy))`，同样 `no_proxy()` 之后只加这一个代理）。`reqwest` 加 `socks` feature（`Cargo.lock` 不变，没有新 crate）。显示与日志里的代理用 `shown_proxy`，去掉 `user:pass@`。经代理失败时报错前加 `through <代理>: `，toast 被截断时也能看到是哪个代理。测试：一个记录请求行的假 HTTP 代理，经托管内核（Mixed 端口指向它）和经代理都请求了 `http://subscription.invalid/…`（直连不可能成功）；不存在的 socks5 代理报错以 `through socks5://127.0.0.1:<port>: ` 开头且不含密码。
    - 手动验证（真 mihomo v1.19.33，临时 `XDG_*`，托管内核 Mixed 27891，tmux 80×24 与 60×20；没有碰 FlClash 与用户自己的托管内核）：设置页切换三种方式，`settings.toml` 随之变化，无效地址被拒、框不关；经 `http://127.0.0.1:1` 导入：`连接中…` → `第 2 次 · 连接中…` → `导入失败：through http://127.0.0.1:1: …`，`tabby.log` 有两条重试和一条失败，订阅 token 出现 0 次；经托管内核导入用户的真实订阅（63.5 KB）成功，中间两次约 3 秒断流；直连 `u` 更新：约 3 秒 `连接中…`，51.5 KB 处断流约 9 秒后继续，`检查中…`，随后恢复用量显示。结束后临时单元已停，临时目录已删。
