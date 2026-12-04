use clap::{Subcommand, ValueEnum};
use serde_json::{Value, json};

use crate::{
    api::{client::ApiClient, models::Mode},
    app::{Change, Patch, Port},
    config::{CORE_PROFILE, Settings},
};

use super::{
    Error, Result, Switch,
    controller::{parse_mode, require_mihomo},
    managed::LogLevel,
};

#[derive(Debug, Subcommand)]
pub enum Profiles {
    /// 列出 config.toml 中命名的控制器配置
    List,
}

#[derive(Debug, Subcommand)]
pub enum Runtime {
    /// 查看运行配置
    Get,
    /// 修改运行配置
    #[command(subcommand)]
    Set(RuntimeSetting),
    /// 重载控制器的配置文件
    Reload,
    /// 清空 `FakeIP` 缓存（mihomo）
    FlushFakeIp,
    /// 更新 GeoData（mihomo）
    UpdateGeo,
    /// 通过控制器重启外部内核（mihomo）
    Restart,
    /// 通过控制器升级外部内核（mihomo）
    Upgrade,
}

impl Runtime {
    pub(super) async fn run(self, client: &ApiClient, settings: &Settings) -> Result<Value> {
        let (change, requires_mihomo, result) = match self {
            Self::Get => return Ok(json!(client.configs().await?)),
            Self::Set(setting) => {
                let patch = setting.patch();
                (
                    Change::Patch(patch),
                    matches!(patch, Patch::Tun(_)),
                    patch.body(),
                )
            }
            Self::Reload => (Change::Reload, false, json!({ "reloaded": true })),
            Self::FlushFakeIp => (Change::FlushFakeIp, true, json!({ "flushed": true })),
            Self::UpdateGeo => (Change::UpdateGeo, true, json!({ "updated": true })),
            Self::Restart | Self::Upgrade if settings.profile == CORE_PROFILE => {
                return Err(Error::new(
                    "MANAGED_CORE",
                    "托管内核请使用 tabby core restart 或 core upgrade",
                ));
            }
            Self::Restart => (Change::Restart, true, json!({ "restarted": true })),
            Self::Upgrade => (Change::Upgrade, true, json!({ "upgraded": true })),
        };
        if requires_mihomo {
            require_mihomo(client).await?;
        }
        change.send(client).await?;
        Ok(result)
    }
}

#[derive(Debug, Subcommand)]
pub enum RuntimeSetting {
    /// 设置代理模式
    Mode {
        #[arg(value_parser = parse_mode)]
        value: Mode,
    },
    /// 设置局域网连接
    AllowLan { value: Switch },
    /// 设置 IPv6
    Ipv6 { value: Switch },
    /// 设置内核日志等级
    LogLevel { value: LogLevel },
    /// 设置代理端口（0 表示关闭）
    Port { port: PortKind, value: u16 },
    /// 设置 mihomo 的 TUN
    Tun { value: Switch },
}

impl RuntimeSetting {
    fn patch(self) -> Patch {
        match self {
            Self::Mode { value } => Patch::Mode(value),
            Self::AllowLan { value } => Patch::AllowLan(value.enabled()),
            Self::Ipv6 { value } => Patch::Ipv6(value.enabled()),
            Self::LogLevel { value } => Patch::LogLevel(value.name()),
            Self::Port { port, value } => Patch::Port(port.into(), value),
            Self::Tun { value } => Patch::Tun(value.enabled()),
        }
    }
}

#[derive(Clone, Copy, Debug, ValueEnum)]
pub enum PortKind {
    Http,
    Socks,
    Mixed,
    Redir,
    Tproxy,
}

impl From<PortKind> for Port {
    fn from(value: PortKind) -> Self {
        match value {
            PortKind::Http => Self::Http,
            PortKind::Socks => Self::Socks,
            PortKind::Mixed => Self::Mixed,
            PortKind::Redir => Self::Redir,
            PortKind::Tproxy => Self::Tproxy,
        }
    }
}

#[cfg(test)]
mod tests {
    use clap::Parser;
    use wiremock::{
        Mock, MockServer, ResponseTemplate,
        matchers::{body_json, method, path},
    };

    use super::*;
    use crate::{Cli, cli::execute};

    #[tokio::test]
    async fn a_port_command_changes_only_the_targeted_controller_setting() {
        let server = MockServer::start().await;
        let patch = json!({ "socks-port": 1080 });
        Mock::given(method("PATCH"))
            .and(path("/configs"))
            .and(body_json(&patch))
            .respond_with(ResponseTemplate::new(204))
            .expect(1)
            .mount(&server)
            .await;
        let cli = Cli::try_parse_from([
            "tabby",
            "--url",
            &server.uri(),
            "settings",
            "set",
            "port",
            "socks",
            "1080",
        ])
        .unwrap();
        let result = execute(cli.command.unwrap(), &cli.overrides, None)
            .await
            .unwrap();
        assert_eq!(result, patch);
    }
}
