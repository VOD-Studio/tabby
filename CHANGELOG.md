# Changelog

All notable changes to tabby are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.6.0] - 2026-12-25

The `-with-mahoro` archives ship mahoro v1.19.34; the `-with-mihomo` archives ship mihomo v1.19.36.

### Added

- subscriptions: schedule updates after the tui exits
- subscriptions: enable background updates by default
- ui: display mahoro kernel identity
- proxies: support smart groups and unfixing
- core: support mahoro as default managed core

### Fixed

- cli: parse core dns set values as json
- ci: satisfy rust 1.101 clippy checks
- deps: resolve rustsec advisories and yanked crates

## [0.5.1] - 2026-12-04

The `-with-mihomo` archives ship mihomo v1.19.33.

### Added

- cli: add non-interactive controller commands
- cli: manage the core without a terminal
- cli: manage and schedule subscription updates
- cli: stream live controller events as json
- cli: discover profiles and edit runtime settings
- rules: add persistent managed rule overrides

### Fixed

- deps: resolve rustsec audit failures
- core: serialize writes across tabby processes
- deps: update yanked pin-project-lite

### Changed

- connections: index visible rows between table updates
- connections: reuse ascii filter buffer across rows

## [0.4.0] - 2026-11-24

The `-with-mihomo` archives ship mihomo v1.19.33.

### Added

- config: remember the last selected controller
- site: add the tabby homepage and download page

### Fixed

- test: await tun settings save before cleanup
- packaging: install release binaries with homebrew

## [0.3.1] - 2026-11-23

The `-with-mihomo` archives ship mihomo v1.19.33.

This release includes the [0.3.0 changes](https://github.com/VOD-Studio/tabby/blob/v0.3.1/CHANGELOG.md#030---2026-11-23); 0.3.0's release build did not complete.

### Fixed

- ci: install cargo-about on intel macos

## [0.3.0] - 2026-11-23

The `-with-mihomo` archives ship mihomo v1.19.33.

### Added

- logs: show a scrollbar on the log panel
- rules: show a scrollbar beside the table rows
- connections: show a scrollbar beside the table rows
- providers: show a scrollbar on the provider list
- subscriptions: show a scrollbar on the subscription list
- settings: show a scrollbar on the settings list
- proxies: show scrollbars on the groups, the node grid and the picker
- **Breaking:** ui: go to the top with gg, as in vim
- ui: show scrollbars on the help, profile, theme and dns popups
- ui: click or drag a scrollbar to scroll there
- **Breaking:** logs: put a cursor on log lines
- logs: show the whole line under the cursor on enter
- logs: copy the line under the cursor with y
- config: honor xdg directories on macos
- core: download the darwin kernel on macos
- core: run the kernel under launchd on macos
- core: start the kernel at login through a launch agent
- core: set the macos system proxy with networksetup
- core: authorize tun on macos with a setuid kernel

### Fixed

- ui: never split a grapheme when wrapping or truncating
- ui: pad help keys by display width
- ui: shorten help descriptions so none is cut at 80 columns
- core: tell the fallback kernel from a reused pid on macos
- core: turn the kernel's dns on with tun
- ci: satisfy rust 1.100 clippy checks

### Changed

- proxies: reuse visible nodes for cursor lookups
- rules: reuse rule filter matches across frames
- connections: defer sorting hidden snapshots
- api: index listed proxy groups during conversion
- core: save managed settings in the background

## [0.2.2] - 2026-11-10

The `-with-mihomo` archives ship mihomo v1.19.33.

### Added

- packaging: arch linux pkgbuild for the aur
- ui: add clay-dark and clay-light built-in themes

### Fixed

- packaging: depend on libgcc, not the gcc-libs meta package

## [0.2.1] - 2026-11-09

The `-with-mihomo` archives ship mihomo v1.19.33.

### Fixed

- dist: retry mihomo downloads and fetch them signed in on ci

## [0.2.0] - 2026-11-09

The `-with-mihomo` archives ship mihomo v1.19.33.

### Added

- ui: show the version in the help popup

## [0.1.0] - 2026-11-09

The `-with-mihomo` archives ship mihomo v1.19.33.

### Added

- tui: init and restore terminal with panic hook
- app: add event loop with tokio select and tick
- app: add Action/Msg dispatch and quit handling
- config: load profiles from config.toml
- cli: add clap args with env/config override precedence
- log: write tracing logs to state dir
- api: add ApiClient with auth and no_proxy
- api: add error type and HTTP status mapping
- api: add version and configs endpoints
- ui: add semantic theme with terminal palette
- ui: add tokyo-night and catppuccin-mocha themes
- ui: add header with core badge, mode pill and status
- ui: add tab bar and page routing
- ui: add contextual key hints footer
- ui: add toast notifications
- ui: add popup
- ui: add help overlay
- ui: add loading and error states
- ui: add disconnected banner
- api: add proxies models and endpoints
- ui: add empty state
- proxies: render group list panel
- proxies: render node card grid with delay colors
- proxies: select node in selector group
- proxies: test delay for node and group with spinner
- proxies: sort and filter nodes
- proxies: 2D navigation in node grid
- app: page by half viewport
- proxies: distinguish failed and timed-out delay tests
- proxies: lead with GLOBAL in global mode
- proxies: refetch proxies after select and group test
- proxies: natural sort by name
- api: add websocket subscriber with backoff reconnect
- overview: add traffic chart and mode switcher
- overview: add stat cards and core info
- connections: render live table with speed diff
- connections: sort, filter and detail popup
- connections: close connections with confirm dialog
- logs: stream logs with level filter and pause
- rules: list and filter rules
- providers: update and health check providers
- settings: patch configs and run maintenance actions
- app: switch profiles at runtime
- ui: responsive layout for narrow terminals
- ui: optional nerd font icons
- config: apply theme overrides
- ui: add stripe and bg colors and four built-in themes
- config: load user theme files by name or path
- ui: pick a theme at runtime and save it to config.toml
- app: mouse capture, hit map, tabs and wheel
- ui: click to select, double-click to activate
- ui: sort by clicked column and switch mode by pill
- ui: show mouse actions in the help overlay
- core: run a managed mihomo in the background
- core: download and update mihomo releases
- subscriptions: import, switch and update subscriptions
- settings: persist managed core settings
- core: authorize tun with setcap
- subscriptions: auto-update subscriptions
- core: start the managed core at login
- core: set system proxy on gnome and kde
- subscriptions: decrypt age-encrypted subscriptions
- subscriptions: rename, set the interval and change the age key
- settings: edit the managed core's dns overrides
- core: run a mihomo found on path
- core: seed the kernel from the one shipped with tabby
- subscriptions: log why an import or update failed
- core: give up a subscription download when it goes quiet, and retry it
- subscriptions: show how much a download got and how fast
- settings: choose how subscriptions are downloaded
- cli: show the commit tabby was built from in --version

### Fixed

- ui: show localized error summary with raw detail
- proxies: sort timeouts before failures by delay
- app: refetch proxies when streams recover
- logs: show reconnecting while the log stream resubscribes
- proxies: include proxy-provider nodes
- ui: keep popup borders intact over wide characters
- ui: describe enter on the proxy group list in help
- ui: paint the cursor over drawn rows
- ui: repaint cells a cut wide character blanks
- subscriptions: say when a download waits or is checked, and name a failed proxy first

