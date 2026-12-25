use std::{path::Path, sync::Arc};

use clap::{Subcommand, ValueEnum};
use serde_json::{Value, json};

use crate::{
    api::{client::ApiClient, models::Mode},
    config::Config,
    core::{DNS_KEYS, DnsKind, ManagedCore, Persist, Upgrade},
};

use super::{Error, Result, Switch, apply_saved, controller::parse_mode, managed_core};

#[derive(Debug, Subcommand)]
pub enum Core {
    /// 查看托管内核是否已初始化、是否在运行
    Status,
    /// 启动托管内核
    Start,
    /// 恢复桌面代理并停止托管内核
    Stop,
    /// 重启托管内核
    Restart,
    /// 重新生成并载入运行配置
    Reload,
    /// 下载并安装内核
    Install,
    /// 检查是否有新版内核
    CheckUpgrade,
    /// 安装新版内核，内核已运行时会重启
    Upgrade,
    /// 查看托管设置
    Settings,
    /// 保存和应用托管设置
    #[command(subcommand)]
    Set(Setting),
    /// 查看或修改 DNS 覆盖
    #[command(subcommand)]
    Dns(Dns),
    /// 查看或设置登录时启动
    #[command(subcommand)]
    LoginStart(LoginStart),
    /// 查看或设置桌面系统代理
    #[command(subcommand)]
    SystemProxy(SystemProxy),
}

impl Core {
    pub(super) async fn run(self, file: &Config, data: Option<&Path>) -> Result<Value> {
        if matches!(self, Self::Status | Self::Stop)
            && file.has_core()
            && let Some(data) = data
            && ManagedCore::existing_endpoint(data)
                .map_err(|err| Error::config(&err))?
                .is_none()
        {
            return Ok(json!({ "initialized": false, "running": false }));
        }
        let core = managed_core(file, data)?;
        Ok(match self {
            Self::Status => {
                let (running, tun_authorized) = tokio::join!(core.alive(), core.tun_authorized());
                json!({
                    "initialized": true,
                    "kind": core.kernel(),
                    "running": running,
                    "binary": core.binary().ok(),
                    "tun_authorized": tun_authorized,
                })
            }
            Self::Start | Self::Restart => {
                if matches!(self, Self::Start) {
                    core.ensure_running(|_| {}).await?;
                } else {
                    core.restart().await?;
                }
                let mut status = json!({ "running": true });
                if let Err(err) = core.sync_background_updates().await {
                    status["schedule_error"] = json!(Error::from(err));
                }
                status
            }
            Self::Stop => {
                let restored = core.restore_system_proxy().await;
                core.stop().await?;
                restored
                    .map_err(|err| Error::from(err).with_details(json!({ "running": false })))?;
                json!({ "running": false })
            }
            Self::Reload => {
                core.regenerate().await?;
                return apply_saved(&core, json!({ "config": "regenerated" })).await;
            }
            Self::Install => return install(&core, false).await,
            Self::CheckUpgrade => match core.check_upgrade().await? {
                Upgrade::Current(version) => json!({ "available": false, "version": version }),
                Upgrade::Available(release) => json!({ "available": true, "version": release.tag }),
            },
            Self::Upgrade => return install(&core, true).await,
            Self::Settings => {
                let mut settings = core.settings();
                settings.subscription_download.proxy.clear();
                json!(settings)
            }
            Self::Set(setting) => return setting.run(&core).await,
            Self::Dns(command) => return command.run(&core).await,
            Self::LoginStart(command) => return command.run(&core).await,
            Self::SystemProxy(command) => return command.run(&core).await,
        })
    }
}

async fn install(core: &ManagedCore, upgrade: bool) -> Result<Value> {
    if core.is_user_binary() {
        return Err(Error::new("EXTERNAL_BINARY", "当前内核由安装来源负责更新"));
    }
    let release = match core.check_upgrade().await? {
        Upgrade::Current(version) => return Ok(json!({ "installed": false, "version": version })),
        Upgrade::Available(release) => release,
    };
    let was_running = upgrade && core.alive().await;
    core.install(&release, |_| {}).await?;
    if was_running {
        core.restart().await.map_err(|err| {
            Error::from(err).with_details(json!({ "installed": true, "version": release.tag }))
        })?;
    }
    Ok(json!({ "installed": true, "version": release.tag, "restarted": was_running }))
}

#[derive(Clone, Copy, Debug, ValueEnum)]
pub enum LogLevel {
    Silent,
    Error,
    Warning,
    Info,
    Debug,
}

impl LogLevel {
    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Silent => "silent",
            Self::Error => "error",
            Self::Warning => "warning",
            Self::Info => "info",
            Self::Debug => "debug",
        }
    }
}

#[derive(Debug, Subcommand)]
pub enum Setting {
    /// 设置代理模式
    Mode {
        #[arg(value_parser = parse_mode)]
        value: Mode,
    },
    /// 设置 Mixed 端口，0 表示关闭
    MixedPort { value: u16 },
    /// 设置是否允许局域网连接
    AllowLan { value: Switch },
    /// 设置 IPv6
    Ipv6 { value: Switch },
    /// 设置内核日志等级
    LogLevel { value: LogLevel },
    /// 设置 TUN，开启时内核须已获得系统授权
    Tun { value: Switch },
}

impl Setting {
    pub(super) async fn run(self, core: &Arc<ManagedCore>) -> Result<Value> {
        let (change, details) = match self {
            Self::Mode { value } => (
                Persist::Mode(value.name().to_owned()),
                json!({ "mode": value.name() }),
            ),
            Self::MixedPort { value } => {
                (Persist::MixedPort(value), json!({ "mixed_port": value }))
            }
            Self::AllowLan { value } => (
                Persist::AllowLan(value.enabled()),
                json!({ "allow_lan": value.enabled() }),
            ),
            Self::Ipv6 { value } => (
                Persist::Ipv6(value.enabled()),
                json!({ "ipv6": value.enabled() }),
            ),
            Self::LogLevel { value } => (
                Persist::LogLevel(value.name().to_owned()),
                json!({ "log_level": value.name() }),
            ),
            Self::Tun { value } => {
                if value.enabled() && !core.tun_authorized().await {
                    return Err(Error::new("AUTH_REQUIRED", "请先为内核授予 TUN 权限"));
                }
                (
                    Persist::Tun(value.enabled()),
                    json!({ "tun": value.enabled() }),
                )
            }
        };
        let mixed_port = match change {
            Persist::MixedPort(port) => Some(port),
            _ => None,
        };
        Arc::clone(core).persist_background(change).await?;
        let result = apply_saved(core, details).await?;
        if let Some(port) = mixed_port
            && result["applied"] == true
            && core.system_proxy().enabled
        {
            core.set_system_proxy(port != 0, port)
                .await
                .map_err(|err| Error::from(err).with_details(result.clone()))?;
        }
        Ok(result)
    }
}

#[derive(Debug, Subcommand)]
pub enum Dns {
    /// 查看 DNS 覆盖
    Get,
    /// 设置 DNS 键，值使用 JSON
    Set {
        key: String,
        #[arg(value_parser = parse_json)]
        value: Value,
    },
    /// 去掉 DNS 键的覆盖
    Unset { key: String },
}

fn parse_json(text: &str) -> std::result::Result<Value, String> {
    serde_json::from_str(text).map_err(|err| format!("JSON 值不合法：{err}"))
}

impl Dns {
    async fn run(self, core: &ManagedCore) -> Result<Value> {
        let (key, value) = match self {
            Self::Get => return Ok(json!(core.settings().dns)),
            Self::Set { key, value } => (key, Some(value)),
            Self::Unset { key } => (key, None),
        };
        if !DNS_KEYS.contains(&key.as_str()) {
            return Err(Error::new(
                "UNKNOWN_DNS_KEY",
                format!("不支持的 DNS 键 {key}"),
            ));
        }
        let parsed = value.as_ref().map(|raw| dns_value(&key, raw)).transpose()?;
        let details = json!({ "key": key, "value": parsed });
        core.set_dns(&key, parsed).await?;
        apply_saved(core, details).await
    }
}

fn dns_value(key: &str, value: &Value) -> Result<toml::Value> {
    let matches = match DnsKind::of(key) {
        DnsKind::Switch => value.is_boolean(),
        DnsKind::Choice(choices) => value.as_str().is_some_and(|text| choices.contains(&text)),
        DnsKind::Text => value.is_string(),
        DnsKind::List => value
            .as_array()
            .is_some_and(|items| items.iter().all(Value::is_string)),
    };
    if !matches {
        return Err(Error::new(
            "INVALID_DNS_VALUE",
            format!("DNS 键 {key} 的 JSON 值不合法"),
        ));
    }
    toml::Value::try_from(value).map_err(|_| Error::new("INVALID_DNS_VALUE", "DNS 值不合法"))
}

#[derive(Debug, Subcommand)]
pub enum LoginStart {
    /// 查看登录启动状态
    Get,
    /// 开启或关闭登录启动
    Set { value: Switch },
}

impl LoginStart {
    async fn run(self, core: &ManagedCore) -> Result<Value> {
        if let Self::Set { value } = self {
            core.set_login_start(value.enabled()).await?;
        }
        Ok(
            json!({ "enabled": core.login_start_enabled(), "supported": core.supports_session_jobs().await }),
        )
    }
}

#[derive(Debug, Subcommand)]
pub enum SystemProxy {
    /// 查看桌面系统代理状态
    Get,
    /// 开启或恢复桌面系统代理
    Set { value: Switch },
}

impl SystemProxy {
    async fn run(self, core: &ManagedCore) -> Result<Value> {
        if let Self::Set { value } = self {
            if value.enabled() {
                let client = ApiClient::new(&core.url(), Some(core.secret()))
                    .map_err(|err| Error::config(&err))?;
                let port = client
                    .configs()
                    .await?
                    .mixed_port
                    .filter(|&port| port != 0)
                    .ok_or_else(|| Error::new("MIXED_PORT_DISABLED", "Mixed 端口没有启用"))?;
                core.set_system_proxy(true, port).await?;
            } else {
                core.restore_system_proxy().await?;
            }
        }
        let state = core.system_proxy();
        Ok(json!({ "supported": state.supported, "enabled": state.enabled }))
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use wiremock::{
        Mock, MockServer, ResponseTemplate,
        matchers::{method, path, query_param},
    };

    use super::*;
    use crate::core::testing::{Recorder, answer, core_at, free_port, scratch};

    #[tokio::test]
    async fn enabling_tun_without_authority_leaves_the_setting_off() {
        let dir = scratch("cli-tun-authorization");
        let runner = Recorder::new(|_| answer(0, ""));
        let core = Arc::new(core_at(&dir, free_port(), &runner, false));
        let error = Setting::Tun { value: Switch::On }
            .run(&core)
            .await
            .unwrap_err();
        assert_eq!(error.code, "AUTH_REQUIRED");
        assert!(!core.settings().tun.enable);
        assert!(!dir.join("core/settings.toml").exists());
        fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn reports_a_reload_failure_after_the_setting_was_saved() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/version"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "version": "1.19.33", "meta": true
            })))
            .mount(&server)
            .await;
        Mock::given(method("PUT"))
            .and(path("/configs"))
            .and(query_param("force", "true"))
            .respond_with(ResponseTemplate::new(500))
            .expect(1)
            .mount(&server)
            .await;
        let dir = scratch("cli-reload-failed");
        let runner = Recorder::new(|_| answer(0, ""));
        let core = Arc::new(core_at(&dir, server.address().port(), &runner, false));
        core.regenerate().await.unwrap();
        let error = Setting::Mode {
            value: Mode::Direct,
        }
        .run(&core)
        .await
        .unwrap_err();
        assert_eq!(error.code, "RELOAD_FAILED");
        assert_eq!(error.details, Some(json!({ "mode": "direct" })));
        let saved = fs::read_to_string(dir.join("core/settings.toml")).unwrap();
        assert!(saved.contains("mode = \"direct\""));
        fs::remove_dir_all(dir).unwrap();
    }
}
