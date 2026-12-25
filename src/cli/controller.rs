use std::time::Duration;

use clap::{Subcommand, ValueEnum};
use serde_json::{Value, json};

use crate::{
    api::{client::ApiClient, models::Mode as ProxyMode},
    config::Settings,
};

use super::{Error, Result};

#[derive(Debug, Subcommand)]
pub enum Proxies {
    /// 列出代理组和节点
    List,
    /// 为代理组选择或固定节点
    Select {
        #[arg(long)]
        group: String,
        #[arg(long)]
        node: String,
    },
    /// 解锁自动代理组的手动固定节点
    Unfix {
        #[arg(long)]
        group: String,
    },
    /// 测试节点延迟（毫秒）
    Delay {
        name: String,
        #[arg(long)]
        provider: Option<String>,
        #[arg(long)]
        test_url: Option<String>,
        #[arg(long, value_parser = clap::value_parser!(u32).range(1..))]
        timeout_ms: Option<u32>,
    },
    /// 测试代理组内各节点的延迟（mihomo）
    GroupDelay {
        group: String,
        #[arg(long)]
        test_url: Option<String>,
        #[arg(long, value_parser = clap::value_parser!(u32).range(1..))]
        timeout_ms: Option<u32>,
    },
}

impl Proxies {
    pub(super) async fn run(self, client: &ApiClient, settings: &Settings) -> Result<Value> {
        Ok(match self {
            Self::List => {
                let proxies = client.proxies().await?;
                let group_order: Vec<_> = proxies.groups().map(|group| &group.name).collect();
                json!({ "proxies": proxies.entries(), "group_order": group_order })
            }
            Self::Select { group, node } => {
                client.select_proxy(&group, &node).await?;
                json!({ "group": group, "node": node })
            }
            Self::Unfix { group } => {
                require_mihomo(client).await?;
                client.unfix_proxy(&group).await?;
                json!({ "group": group })
            }
            Self::Delay {
                name,
                provider,
                test_url,
                timeout_ms,
            } => {
                let delay = client
                    .proxy_delay(
                        &name,
                        provider.as_deref(),
                        test_url.as_deref().unwrap_or(&settings.delay_url),
                        timeout_ms.unwrap_or(settings.delay_timeout_ms),
                    )
                    .await?;
                json!({ "name": name, "delay_ms": delay })
            }
            Self::GroupDelay {
                group,
                test_url,
                timeout_ms,
            } => {
                require_mihomo(client).await?;
                let delays = client
                    .group_delay(
                        &group,
                        test_url.as_deref().unwrap_or(&settings.delay_url),
                        timeout_ms.unwrap_or(settings.delay_timeout_ms),
                    )
                    .await?;
                json!({ "group": group, "delays_ms": delays })
            }
        })
    }
}

#[derive(Debug, Subcommand)]
pub enum Mode {
    /// 查看代理模式
    Get,
    /// 将代理模式设为 rule、global 或 direct
    Set {
        #[arg(value_parser = parse_mode)]
        mode: ProxyMode,
    },
}

pub(super) fn parse_mode(value: &str) -> std::result::Result<ProxyMode, &'static str> {
    ProxyMode::parse(value).ok_or("请使用 rule、global 或 direct")
}

impl Mode {
    pub(super) async fn run(self, client: &ApiClient) -> Result<Value> {
        Ok(match self {
            Self::Get => {
                let current = client.configs().await?;
                let mode = current
                    .mode()
                    .map_or(current.mode.as_str(), |mode| mode.name());
                json!({ "mode": mode })
            }
            Self::Set { mode } => {
                let patch = json!({ "mode": mode.name() });
                client.patch_configs(&patch).await?;
                patch
            }
        })
    }
}

#[derive(Clone, Copy, Debug, ValueEnum)]
pub enum ProviderKind {
    Proxy,
    Rule,
}

#[derive(Debug, Subcommand)]
pub enum Providers {
    /// 列出代理或规则提供者
    List { kind: ProviderKind },
    /// 更新指定提供者
    Update { kind: ProviderKind, name: String },
    /// 对代理提供者中的节点执行健康检查
    Healthcheck {
        name: String,
        #[arg(long, default_value_t = 60, value_parser = clap::value_parser!(u64).range(1..))]
        timeout_secs: u64,
    },
}

impl Providers {
    pub(super) async fn run(self, client: &ApiClient) -> Result<Value> {
        Ok(match self {
            Self::List {
                kind: ProviderKind::Proxy,
            } => json!(client.proxy_providers().await?),
            Self::List {
                kind: ProviderKind::Rule,
            } => {
                require_mihomo(client).await?;
                json!(client.rule_providers().await?)
            }
            Self::Update { kind, name } => {
                match kind {
                    ProviderKind::Proxy => client.update_proxy_provider(&name).await?,
                    ProviderKind::Rule => {
                        require_mihomo(client).await?;
                        client.update_rule_provider(&name).await?;
                    }
                }
                json!({ "name": name })
            }
            Self::Healthcheck { name, timeout_secs } => {
                client
                    .healthcheck_proxy_provider(&name, Duration::from_secs(timeout_secs))
                    .await?;
                json!({ "name": name })
            }
        })
    }
}

#[derive(Debug, Subcommand)]
pub enum Connections {
    /// 查看当前连接的快照
    List,
    /// 读取实时连接快照
    Watch(super::streams::Sampling),
    /// 按 ID 关闭连接，或显式关闭所有连接
    Close {
        #[arg(required_unless_present = "all")]
        id: Option<String>,
        #[arg(long, conflicts_with = "id")]
        all: bool,
    },
}

impl Connections {
    pub(super) async fn run(self, client: &ApiClient, settings: &Settings) -> Result<Value> {
        Ok(match self {
            Self::List => json!(client.connections().await?),
            Self::Watch(command) => {
                use crate::api::{models::LogLevel, stream::Stream};
                return command
                    .run(settings, Stream::Connections, LogLevel::default())
                    .await;
            }
            Self::Close { id: Some(id), .. } => {
                client.close_connection(&id).await?;
                json!({ "id": id })
            }
            Self::Close { id: None, .. } => {
                client.close_all_connections().await?;
                json!({ "all": true })
            }
        })
    }
}

pub(super) async fn require_mihomo(client: &ApiClient) -> Result<()> {
    if client.version().await?.kind().supports_meta() {
        Ok(())
    } else {
        Err(Error::new("UNSUPPORTED_CORE", "此命令需要 mihomo 内核"))
    }
}
