//! Non-interactive entry points for scripts and agents.

mod controller;

use std::{
    io::{self, Write},
    process::ExitCode,
};

use clap::Subcommand;
use serde_json::{Value, json};

use crate::{
    api::{client::ApiClient, error::ApiError},
    config::{Config, Dirs, Overrides},
    ui::text,
};

#[derive(Debug, Subcommand)]
pub enum Command {
    /// 查看控制器版本和运行配置
    Status,
    /// 查看代理、选择节点和测速
    #[command(subcommand)]
    Proxies(controller::Proxies),
    /// 查看或设置代理模式
    #[command(subcommand)]
    Mode(controller::Mode),
    /// 查看规则
    #[command(subcommand)]
    Rules(controller::Rules),
    /// 查看、更新和测试提供者
    #[command(subcommand)]
    Providers(controller::Providers),
    /// 查看或关闭连接
    #[command(subcommand)]
    Connections(controller::Connections),
}

type Result<T> = std::result::Result<T, Error>;

#[derive(Debug)]
struct Error {
    code: &'static str,
    message: String,
}

impl Error {
    fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }

    fn config(err: &color_eyre::Report) -> Self {
        Self::new("CONFIG_ERROR", err.to_string())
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
                let _ = print(
                    &json!({ "ok": false, "error": { "code": err.code, "message": err.message } }),
                    true,
                );
            } else {
                let _ = writeln!(io::stderr(), "{}（{}）", err.message, err.code);
            }
            ExitCode::FAILURE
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
    if let Some(dirs) = dirs {
        file.load_last_controller(&dirs.last_controller_file());
    }
    let settings = file
        .resolve_headless(overrides, dirs.map(|dirs| dirs.data.as_path()))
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
        Command::Rules(controller::Rules::List) => Ok(json!(client.rules().await?)),
        Command::Providers(command) => command.run(&client).await,
        Command::Connections(command) => command.run(&client).await,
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

    #[test]
    fn closing_connections_requires_an_id_or_explicit_all() {
        assert!(Cli::try_parse_from(["tabby", "connections", "close"]).is_err());
        assert!(Cli::try_parse_from(["tabby", "connections", "close", "--all", "id"]).is_err());
        assert!(Cli::try_parse_from(["tabby", "connections", "close", "--all"]).is_ok());
    }
}
