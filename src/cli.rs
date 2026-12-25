//! Non-interactive entry points for scripts and agents.

mod controller;
mod managed;
mod rules;
mod settings;
mod streams;
mod subscriptions;

use std::{
    io::{self, Write},
    process::ExitCode,
    sync::Arc,
};

use clap::{Subcommand, ValueEnum};
use serde::Serialize;
use serde_json::{Value, json};

use crate::{
    api::{client::ApiClient, error::ApiError, models::LogLevel, stream::Stream},
    config::{Config, Dirs, Overrides},
    core::{CoreError, ManagedCore},
    ui::text,
};

#[derive(Debug, Subcommand)]
pub enum Command {
    /// 查看控制器版本和运行配置
    Status,
    /// 查看可选的控制器配置
    #[command(subcommand)]
    Profiles(settings::Profiles),
    /// 查看代理、选择节点和测速
    #[command(subcommand)]
    Proxies(controller::Proxies),
    /// 查看或设置代理模式
    #[command(subcommand)]
    Mode(controller::Mode),
    /// 查看或修改控制器运行设置
    #[command(subcommand)]
    Settings(settings::Runtime),
    /// 查看规则或管理托管内核的规则覆写
    #[command(subcommand)]
    Rules(rules::Rules),
    /// 查看、更新和测试提供者
    #[command(subcommand)]
    Providers(controller::Providers),
    /// 查看或关闭连接
    #[command(subcommand)]
    Connections(controller::Connections),
    /// 读取内核实时日志
    Logs(streams::Logs),
    /// 读取实时流量
    Traffic(streams::Sampling),
    /// 读取实时内存用量（mihomo）
    Memory(streams::Sampling),
    /// 管理 Tabby 托管的 mihomo 内核
    #[command(subcommand)]
    Core(managed::Core),
    /// 管理托管内核的订阅
    #[command(subcommand)]
    Subscriptions(subscriptions::Subscriptions),
}

#[derive(Clone, Copy, Debug, ValueEnum)]
pub enum Switch {
    #[value(alias = "true")]
    On,
    #[value(alias = "false")]
    Off,
}

impl Switch {
    fn enabled(self) -> bool {
        matches!(self, Self::On)
    }
}

type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, Serialize)]
struct Error {
    code: &'static str,
    message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    details: Option<Value>,
}

impl Error {
    fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            details: None,
        }
    }

    fn with_details(mut self, details: Value) -> Self {
        self.details = Some(details);
        self
    }

    fn config(err: &color_eyre::Report) -> Self {
        Self::new("CONFIG_ERROR", err.to_string())
    }
}

impl From<CoreError> for Error {
    fn from(err: CoreError) -> Self {
        let code = match err {
            CoreError::NoBinary { .. } => "CORE_BINARY_MISSING",
            CoreError::PortTaken(_) => "PORT_TAKEN",
            CoreError::StartFailed { .. } => "CORE_START_FAILED",
            CoreError::NoSubscription => "NOT_FOUND",
            CoreError::ActiveSubscription => "ACTIVE_SUBSCRIPTION",
            CoreError::AgeKeyNeeded | CoreError::Age(_) => "AGE_KEY_REQUIRED",
            CoreError::Fetch(_) | CoreError::Download(_) => "DOWNLOAD_FAILED",
            CoreError::Invalid(_) | CoreError::UnsupportedProfile => "INVALID_CORE_CONFIG",
            CoreError::RuleIndex(_) | CoreError::RuleLine => "INVALID_RULE_OVERRIDE",
            CoreError::NeedsServiceManager => "SERVICE_MANAGER_UNAVAILABLE",
            CoreError::NoDesktopProxy => "SYSTEM_PROXY_UNAVAILABLE",
            _ => "CORE_ERROR",
        };
        Self::new(code, text::core_title(&err))
    }
}

impl From<ApiError> for Error {
    fn from(err: ApiError) -> Self {
        let code = match err {
            ApiError::Unauthorized => "UNAUTHORIZED",
            ApiError::NotFound => "NOT_FOUND",
            ApiError::Http { .. } => "CONTROLLER_ERROR",
            ApiError::Timeout => "TIMEOUT",
            ApiError::Connect(_) => "CONTROLLER_UNREACHABLE",
            ApiError::Decode(_) => "INVALID_RESPONSE",
        };
        Self::new(code, text::describe(&err))
    }
}

pub async fn run(command: Command, overrides: &Overrides, compact: bool) -> ExitCode {
    let compact = compact || command.follows();
    match execute(command, overrides, Dirs::current().as_ref()).await {
        Ok(data) => match print(&json!({ "ok": true, "data": data }), compact) {
            Ok(()) => ExitCode::SUCCESS,
            Err(err) if err.kind() == io::ErrorKind::BrokenPipe => ExitCode::SUCCESS,
            Err(err) => {
                let _ = writeln!(io::stderr(), "无法输出命令结果：{err}");
                ExitCode::FAILURE
            }
        },
        Err(err) => {
            if compact {
                let _ = print(&json!({ "ok": false, "error": err }), true);
            } else {
                let _ = writeln!(io::stderr(), "{}（{}）", err.message, err.code);
            }
            ExitCode::FAILURE
        }
    }
}

impl Command {
    fn follows(&self) -> bool {
        match self {
            Self::Logs(command) => command.sampling.follow,
            Self::Traffic(command)
            | Self::Memory(command)
            | Self::Connections(controller::Connections::Watch(command)) => command.follow,
            _ => false,
        }
    }
}

fn print(value: &Value, compact: bool) -> io::Result<()> {
    let mut out = io::stdout().lock();
    if compact {
        serde_json::to_writer(&mut out, value)?;
    } else {
        serde_json::to_writer_pretty(&mut out, value)?;
    }
    writeln!(out)?;
    out.flush()
}

async fn execute(command: Command, overrides: &Overrides, dirs: Option<&Dirs>) -> Result<Value> {
    let path = dirs.map(Dirs::config_file);
    let mut file = Config::load(path.as_deref()).map_err(|err| Error::config(&err))?;
    let data = dirs.map(|dirs| dirs.data.as_path());
    let command = match command {
        Command::Core(command) => return command.run(&file, data).await,
        Command::Subscriptions(command) => return command.run(&file, data).await,
        Command::Rules(rules::Rules::Override(command)) => return command.run(&file, data).await,
        Command::Profiles(settings::Profiles::List) => {
            let names: Vec<_> = file.profile_names().collect();
            return Ok(json!({ "profiles": names, "managed": file.has_core() }));
        }
        command => command,
    };
    if let Some(dirs) = dirs {
        file.load_last_controller(&dirs.last_controller_file());
    }
    let settings = file
        .resolve_headless(overrides, data)
        .map_err(|err| Error::config(&err))?;
    let client = ApiClient::new(&settings.url, settings.secret.as_deref())
        .map_err(|err| Error::config(&err))?;
    match command {
        Command::Status => {
            let (version, configs) = tokio::try_join!(client.version(), client.configs())?;
            Ok(json!({ "profile": settings.profile, "version": version, "configs": configs }))
        }
        Command::Proxies(command) => command.run(&client, &settings).await,
        Command::Mode(command) => command.run(&client).await,
        Command::Settings(command) => command.run(&client, &settings).await,
        Command::Rules(rules::Rules::List) => Ok(json!(client.rules().await?)),
        Command::Providers(command) => command.run(&client).await,
        Command::Connections(command) => command.run(&client, &settings).await,
        Command::Logs(command) => {
            command
                .sampling
                .run(&settings, Stream::Logs, command.level)
                .await
        }
        Command::Traffic(command) => {
            command
                .run(&settings, Stream::Traffic, LogLevel::default())
                .await
        }
        Command::Memory(command) => {
            controller::require_mihomo(&client).await?;
            command
                .run(&settings, Stream::Memory, LogLevel::default())
                .await
        }
        Command::Core(_)
        | Command::Subscriptions(_)
        | Command::Profiles(_)
        | Command::Rules(rules::Rules::Override(_)) => {
            unreachable!("local commands are dispatched before controller setup")
        }
    }
}

fn managed_core(file: &Config, data: Option<&std::path::Path>) -> Result<Arc<ManagedCore>> {
    file.make_core(data)
        .map_err(|err| Error::config(&err))?
        .map(Arc::new)
        .ok_or_else(|| Error::new("MANAGED_CORE_REQUIRED", "请先在 config.toml 添加 [core]"))
}

async fn apply_saved(core: &ManagedCore, details: Value) -> Result<Value> {
    saved_result(core.reload_if_running().await, details)
}

fn saved_result(applied: std::result::Result<bool, ApiError>, details: Value) -> Result<Value> {
    match applied {
        Ok(applied) => Ok(json!({ "saved": true, "applied": applied, "change": details })),
        Err(err) => Err(Error::new("RELOAD_FAILED", text::describe(&err)).with_details(details)),
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use clap::Parser;
    use wiremock::{
        Mock, MockServer, ResponseTemplate,
        matchers::{body_json, header, method, path},
    };

    use super::*;
    use crate::Cli;

    #[tokio::test]
    async fn selects_a_unicode_node_with_the_profile_secret_without_initializing_the_core() {
        let server = MockServer::start().await;
        Mock::given(method("PUT"))
            .and(path("/proxies/%E8%8A%82%E7%82%B9%2F%25"))
            .and(header("authorization", "Bearer test-secret"))
            .and(body_json(json!({ "name": "香港 01" })))
            .respond_with(ResponseTemplate::new(204))
            .expect(1)
            .mount(&server)
            .await;
        let root = std::env::temp_dir().join(format!("tabby-{}-cli-select", std::process::id()));
        let dirs = Dirs {
            config: root.join("config"),
            data: root.join("data"),
            state: root.join("state"),
        };
        fs::create_dir_all(&dirs.config).unwrap();
        fs::write(
            dirs.config_file(),
            format!(
                "[core]\n[profiles.external]\nurl = \"{}\"\nsecret = \"test-secret\"\n",
                server.uri()
            ),
        )
        .unwrap();
        let cli = Cli::try_parse_from([
            "tabby",
            "--profile",
            "external",
            "proxies",
            "select",
            "--group",
            "节点/%",
            "--node",
            "香港 01",
            "--json",
        ])
        .unwrap();
        assert!(cli.json);
        let result = execute(cli.command.unwrap(), &cli.overrides, Some(&dirs))
            .await
            .unwrap();
        assert_eq!(result, json!({ "group": "节点/%", "node": "香港 01" }));
        assert!(!dirs.data.exists());
        assert!(!dirs.state.exists());
        fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn reports_controller_authentication_failure_with_a_stable_code() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/configs"))
            .respond_with(ResponseTemplate::new(401))
            .mount(&server)
            .await;
        let cli = Cli::try_parse_from(["tabby", "--url", &server.uri(), "mode", "get"]).unwrap();
        let error = execute(cli.command.unwrap(), &cli.overrides, None)
            .await
            .unwrap_err();
        assert_eq!(error.code, "UNAUTHORIZED");
    }

    #[tokio::test]
    async fn rule_override_commands_edit_the_managed_list_with_the_kernel_stopped() {
        use std::os::unix::fs::PermissionsExt;

        async fn command(dirs: &Dirs, args: &[&str]) -> Result<Value> {
            let cli = Cli::try_parse_from(
                ["tabby", "rules", "override"]
                    .into_iter()
                    .chain(args.iter().copied()),
            )
            .unwrap();
            execute(cli.command.unwrap(), &cli.overrides, Some(dirs)).await
        }

        let root = crate::core::testing::scratch("cli-rule-overrides");
        let dirs = Dirs {
            config: root.join("config"),
            data: root.join("data"),
            state: root.join("state"),
        };
        let binary = root.join("mihomo");
        fs::write(&binary, "#!/bin/sh\nexit 0\n").unwrap();
        fs::set_permissions(&binary, fs::Permissions::from_mode(0o700)).unwrap();
        fs::create_dir_all(&dirs.config).unwrap();
        fs::write(dirs.config_file(), format!("[core]\nbinary = {binary:?}\n")).unwrap();

        let a = "AND,((DOMAIN,api.rua.plus),(DST-PORT,29888)),DIRECT";
        let b = "DOMAIN,other.test,REJECT";
        let c = "DOMAIN,edited.test,DIRECT";
        for rule in [a, b] {
            let result = command(&dirs, &["add", rule]).await.unwrap();
            assert_eq!(result["saved"], true);
            assert_eq!(result["applied"], false);
        }
        command(&dirs, &["move", "2", "1"]).await.unwrap();
        command(&dirs, &["set", "2", c]).await.unwrap();
        assert_eq!(command(&dirs, &["list"]).await.unwrap(), json!([b, c]));
        let err = command(&dirs, &["remove", "3"]).await.unwrap_err();
        assert_eq!(err.code, "INVALID_RULE_OVERRIDE");
        command(&dirs, &["remove", "1"]).await.unwrap();
        assert_eq!(command(&dirs, &["list"]).await.unwrap(), json!([c]));
        command(&dirs, &["clear"]).await.unwrap();
        assert_eq!(command(&dirs, &["list"]).await.unwrap(), json!([]));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn closing_connections_requires_an_id_or_explicit_all() {
        assert!(Cli::try_parse_from(["tabby", "connections", "close"]).is_err());
        assert!(Cli::try_parse_from(["tabby", "connections", "close", "--all", "id"]).is_err());
        assert!(Cli::try_parse_from(["tabby", "connections", "close", "--all"]).is_ok());
    }

    #[tokio::test]
    async fn dns_set_parses_json_values_and_checks_unknown_keys_first() {
        use std::os::unix::fs::PermissionsExt;

        async fn command(dirs: &Dirs, args: &[&str]) -> Result<Value> {
            let cli = Cli::try_parse_from(
                ["tabby", "core", "dns"]
                    .into_iter()
                    .chain(args.iter().copied()),
            )
            .unwrap();
            execute(cli.command.unwrap(), &cli.overrides, Some(dirs)).await
        }

        assert!(Cli::try_parse_from(["tabby", "core", "dns", "set", "nameserver", "[1"]).is_err());

        let root = crate::core::testing::scratch("cli-dns-json");
        let dirs = Dirs {
            config: root.join("config"),
            data: root.join("data"),
            state: root.join("state"),
        };
        let binary = root.join("mahoro");
        fs::write(&binary, "#!/bin/sh\nexit 0\n").unwrap();
        fs::set_permissions(&binary, fs::Permissions::from_mode(0o700)).unwrap();
        fs::create_dir_all(&dirs.config).unwrap();
        fs::write(dirs.config_file(), format!("[core]\nbinary = {binary:?}\n")).unwrap();

        command(&dirs, &["set", "nameserver", r#"["1.1.1.1"]"#])
            .await
            .unwrap();
        command(&dirs, &["set", "ipv6", "true"]).await.unwrap();
        command(&dirs, &["set", "enhanced-mode", r#""redir-host""#])
            .await
            .unwrap();
        let saved = command(&dirs, &["get"]).await.unwrap();
        assert_eq!(saved["nameserver"], json!(["1.1.1.1"]));
        assert_eq!(saved["ipv6"], json!(true));
        assert_eq!(saved["enhanced-mode"], json!("redir-host"));

        let err = command(&dirs, &["set", "unknown-key", "true"])
            .await
            .unwrap_err();
        assert_eq!(err.code, "UNKNOWN_DNS_KEY");
        fs::remove_dir_all(root).unwrap();
    }
}
