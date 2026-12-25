use std::{
    fs,
    io::{self, IsTerminal},
    path::{Path, PathBuf},
    sync::Arc,
};

use clap::{ArgGroup, Subcommand, ValueEnum};
use jiff::Timestamp;
use serde_json::{Value, json};

use crate::{
    config::Config,
    core::{ManagedCore, Outcome, Persist, Route, Store, Subscription, proxy_url},
};

use super::{Error, Result, Switch, apply_saved, managed_core};

#[derive(Debug, Subcommand)]
pub enum Subscriptions {
    /// 列出订阅和当前启用的 ID
    List,
    /// 从文件或 URL 导入订阅
    #[command(group(ArgGroup::new("source").required(true).args(["file", "url", "url_stdin"])))]
    Import {
        #[arg(long)]
        file: Option<PathBuf>,
        #[arg(long)]
        url: Option<String>,
        #[arg(long)]
        url_stdin: bool,
        #[arg(long)]
        age_key_file: Option<PathBuf>,
    },
    /// 切换到指定订阅
    Switch { id: String },
    /// 更新单个订阅、全部订阅或到期的 URL 订阅
    #[command(group(ArgGroup::new("target").required(true).args(["id", "all", "due"])))]
    Update {
        id: Option<String>,
        #[arg(long)]
        all: bool,
        #[arg(long)]
        due: bool,
    },
    /// 修改订阅名称
    Rename { id: String, name: String },
    /// 删除未启用的订阅
    Remove { id: String },
    /// 设置自动更新间隔（小时）
    SetInterval {
        id: String,
        #[arg(value_parser = clap::value_parser!(u32).range(1..))]
        hours: u32,
    },
    /// 开启或关闭自动更新
    SetAutoUpdate { id: String, value: Switch },
    /// 查看或设置退出 TUI 后的订阅自动更新
    #[command(subcommand)]
    Background(Background),
    /// 从文件读取新的 age 私钥并更新订阅
    SetAgeKey { id: String, file: PathBuf },
    /// 查看或设置订阅下载方式
    #[command(subcommand)]
    Download(Download),
}

impl Subscriptions {
    pub(super) async fn run(self, config: &Config, data: Option<&Path>) -> Result<Value> {
        if matches!(self, Self::List | Self::Update { due: true, .. })
            && config.has_core()
            && let Some(data) = data
            && ManagedCore::existing_endpoint(data)
                .map_err(|err| Error::config(&err))?
                .is_none()
        {
            return Ok(match self {
                Self::List => summary(&Store::default()),
                _ => json!({ "updated": [], "failed": [] }),
            });
        }
        let core = managed_core(config, data)?;
        match self {
            Self::List => Ok(summary(&core.subscriptions()?)),
            Self::Import {
                file,
                url,
                url_stdin,
                age_key_file,
            } => {
                let key = age_key_file.as_deref().map(read_key).transpose()?;
                let outcome = if let Some(file) = file {
                    core.import_file(&file, key.as_deref()).await?
                } else {
                    let url = if url_stdin {
                        read_url()?
                    } else {
                        url.unwrap_or_default()
                    };
                    core.import_url(&url, key.as_deref(), |_| {}).await?
                };
                let id = outcome.store.subscriptions.last().map(|sub| sub.id.clone());
                report(&core, outcome, id.as_deref(), false).await
            }
            Self::Switch { id } => {
                let outcome = core.switch(&id).await?;
                // Also retry a reload when a previous switch saved the
                // selection but could not apply it to the live controller.
                report(&core, outcome, Some(&id), true).await
            }
            Self::Update { id: Some(id), .. } => {
                let outcome = core.update(&id, |_| {}).await?;
                report(&core, outcome, Some(&id), false).await
            }
            Self::Update { due, .. } => update_many(&core, due).await,
            Self::Rename { id, name } => {
                report(&core, core.rename(&id, &name).await?, Some(&id), false).await
            }
            Self::Remove { id } => report(&core, core.remove(&id).await?, Some(&id), false).await,
            Self::SetInterval { id, hours } => {
                report(
                    &core,
                    core.set_interval(&id, hours).await?,
                    Some(&id),
                    false,
                )
                .await
            }
            Self::SetAutoUpdate { id, value } => {
                let outcome = core.set_auto_update(&id, value.enabled()).await?;
                report(&core, outcome, Some(&id), false).await
            }
            Self::SetAgeKey { id, file } => {
                let outcome = core.set_age_key(&id, &read_key(&file)?, |_| {}).await?;
                report(&core, outcome, Some(&id), false).await
            }
            Self::Background(command) => {
                if let Background::Set { value } = command {
                    core.set_background_updates(value.enabled()).await?;
                }
                let supported = core.supports_session_jobs().await;
                Ok(json!({
                    "enabled": supported && core.background_updates_enabled(),
                    "installed": core.background_updates_installed(),
                    "supported": supported,
                }))
            }
            Self::Download(command) => command.run(&core).await,
        }
    }
}

fn read_key(path: &Path) -> Result<String> {
    fs::read_to_string(path)
        .map(|text| text.trim().to_owned())
        .map_err(|err| Error::new("INPUT_ERROR", format!("无法读取 age 密钥文件：{err}")))
}

fn read_url() -> Result<String> {
    let stdin = io::stdin();
    if stdin.is_terminal() {
        return Err(Error::new("INPUT_ERROR", "请通过管道传入订阅 URL"));
    }
    let mut line = String::new();
    stdin
        .read_line(&mut line)
        .map_err(|err| Error::new("INPUT_ERROR", format!("无法读取订阅 URL：{err}")))?;
    Ok(line.trim().to_owned())
}

fn summary(store: &Store) -> Value {
    json!({
        "active": store.active,
        "subscriptions": store.subscriptions.iter().map(public_subscription).collect::<Vec<_>>(),
    })
}

fn public_subscription(sub: &Subscription) -> Value {
    json!({
        "id": sub.id,
        "name": sub.name,
        "kind": sub.kind,
        "auto_update": sub.auto_update,
        "interval_hours": sub.interval_hours,
        "updated_at": sub.updated_at,
        "usage": sub.usage,
    })
}

async fn report(
    core: &ManagedCore,
    outcome: Outcome,
    id: Option<&str>,
    reload: bool,
) -> Result<Value> {
    let mut change = json!({
        "id": id,
        "name": outcome.name,
        "active": outcome.store.active,
        "subscription": id.and_then(|id| outcome.store.get(id)).map(public_subscription),
    });
    if let Some(err) = outcome.schedule_error {
        change["schedule_error"] = json!(Error::from(err));
    }
    if reload || outcome.reload {
        apply_saved(core, change).await
    } else {
        Ok(json!({ "saved": true, "applied": null, "change": change }))
    }
}

async fn update_many(core: &ManagedCore, due: bool) -> Result<Value> {
    let store = core.subscriptions()?;
    let targets = if due {
        store.due(Timestamp::now().as_second())
    } else {
        store.subscriptions.iter().collect()
    };
    let mut updated = Vec::new();
    let mut failed = Vec::new();
    for sub in targets {
        let id = &sub.id;
        let result = if due {
            core.update_due(id, |_| {}).await
        } else {
            core.update(id, |_| {}).await.map(Some)
        };
        let result = match result {
            Ok(Some(outcome)) => report(core, outcome, Some(id), false).await,
            Ok(None) => continue,
            Err(err) => Err(err.into()),
        };
        match result {
            Ok(value) => updated.push(value),
            Err(err) => failed.push(json!({ "id": id, "error": err })),
        }
    }
    let result = json!({ "updated": updated, "failed": failed });
    if failed.is_empty() {
        Ok(result)
    } else {
        Err(Error::new("SUBSCRIPTION_UPDATE_FAILED", "部分订阅更新失败").with_details(result))
    }
}

#[derive(Clone, Copy, Debug, ValueEnum)]
pub enum DownloadRoute {
    Direct,
    Core,
    Proxy,
}

#[derive(Debug, Subcommand)]
pub enum Background {
    /// 查看订阅后台更新状态
    Get,
    /// 开启或关闭后台更新，不改变各订阅的自动更新开关
    Set { value: Switch },
}

#[derive(Debug, Subcommand)]
pub enum Download {
    /// 查看订阅下载方式
    Get,
    /// 设置订阅下载方式
    Set {
        route: DownloadRoute,
        #[arg(long)]
        proxy: Option<String>,
    },
}

impl Download {
    async fn run(self, core: &Arc<ManagedCore>) -> Result<Value> {
        let mut settings = core.settings().subscription_download;
        if let Self::Set { route, proxy } = self {
            settings.via = match route {
                DownloadRoute::Direct => Route::Direct,
                DownloadRoute::Core => Route::Core,
                DownloadRoute::Proxy => Route::Proxy,
            };
            if let Some(proxy) = proxy {
                if proxy_url(&proxy).is_none() {
                    return Err(Error::new("INVALID_PROXY", "订阅下载代理地址不合法"));
                }
                settings.proxy = proxy;
            }
            if settings.via == Route::Proxy && settings.proxy.is_empty() {
                return Err(Error::new(
                    "INVALID_PROXY",
                    "请使用 --proxy 指定订阅下载代理",
                ));
            }
            Arc::clone(core)
                .persist_background(Persist::SubscriptionDownload(settings.clone()))
                .await?;
        }
        Ok(json!({ "via": settings.via, "proxy_configured": !settings.proxy.is_empty() }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn an_import_survives_a_timer_failure_and_the_next_start_can_retry() {
        use crate::core::testing::{Recorder, answer, core_at, free_port, scratch};
        use wiremock::{Mock, MockServer, ResponseTemplate, matchers::method};

        let dir = scratch("timer-import-retry");
        let refuses = Recorder::new(|cmd| {
            let enable = cmd.args.get(1).is_some_and(|arg| arg == "enable");
            answer(i32::from(enable), "")
        });
        let port = free_port();
        let core = core_at(&dir, port, &refuses, true);
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .respond_with(ResponseTemplate::new(200).set_body_string("proxies: []\nrules: []\n"))
            .mount(&server)
            .await;
        let outcome = core.import_url(&server.uri(), None, |_| {}).await.unwrap();
        let id = outcome.store.active.clone().unwrap();
        let response = report(&core, outcome, Some(&id), false).await.unwrap();
        assert_eq!(response["saved"], true);
        assert_eq!(response["change"]["schedule_error"]["code"], "CORE_ERROR");
        assert!(!core.background_updates_installed());

        let accepts = Recorder::new(|_| answer(0, ""));
        let reopened = core_at(&dir, port, &accepts, true);
        reopened.sync_background_updates().await.unwrap();
        assert!(reopened.background_updates_installed());
        assert_eq!(reopened.subscriptions().unwrap().active, Some(id));
        assert_eq!(server.received_requests().await.unwrap().len(), 1);
        fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn a_fresh_worker_updates_only_due_urls_and_reloads_the_active_profile_once() {
        use crate::core::testing::{self, Recorder, answer, core_at, free_port, scratch};
        use wiremock::{Mock, MockServer, ResponseTemplate, matchers::method};

        let dir = scratch("scheduled-cli");
        let recorder = Recorder::new(|_| answer(0, ""));
        let port = free_port();
        testing::serve(port, testing::Reply::Mihomo, std::time::Duration::ZERO);
        let server = MockServer::start().await;
        let yaml = "proxies: []\nrules:\n  - MATCH,DIRECT\n";
        Mock::given(method("GET"))
            .respond_with(ResponseTemplate::new(200).set_body_string(yaml))
            .mount(&server)
            .await;
        let core = core_at(&dir, port, &recorder, true);
        let url = format!("{}/sub", server.uri());
        for _ in 0..3 {
            core.import_url(&url, None, |_| {}).await.unwrap();
        }
        let file = dir.join("local.yaml");
        fs::write(&file, yaml).unwrap();
        let mut store = core.import_file(&file, None).await.unwrap().store;
        fs::remove_file(file).unwrap();
        store.subscriptions[0].updated_at = 0;
        store.subscriptions[1].updated_at = 0;
        store.subscriptions[1].auto_update = false;
        store.subscriptions[3].updated_at = 0;
        store.save(&dir.join("core/subscriptions.toml")).unwrap();
        drop(core);

        let worker = core_at(&dir, port, &recorder, true);
        let result = update_many(&worker, true).await.unwrap();
        assert_eq!(result["updated"][0]["applied"], true);
        assert_eq!(result["updated"][0]["change"]["id"], store.active.unwrap());
        assert_eq!(
            update_many(&worker, true).await.unwrap(),
            json!({"updated": [], "failed": []})
        );
        assert_eq!(server.received_requests().await.unwrap().len(), 4);
        let reloads = testing::requests_to(port)
            .into_iter()
            .filter(|request| request.starts_with("PUT /configs"))
            .count();
        assert_eq!(reloads, 1);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn listing_a_subscription_omits_its_source_and_key() {
        let store = Store {
            active: Some("example".to_owned()),
            subscriptions: vec![Subscription {
                id: "example".to_owned(),
                name: "测试订阅".to_owned(),
                kind: crate::core::Kind::Url,
                source: "http://example.test/?token=private-url-token".to_owned(),
                auto_update: true,
                interval_hours: 24,
                updated_at: 8,
                retry_after: None,
                usage: None,
                age_key: Some("private-age-key".to_owned()),
            }],
        };
        let output = summary(&store);
        assert_eq!(output["active"], "example");
        assert_eq!(output["subscriptions"][0]["name"], "测试订阅");
        assert!(!output.to_string().contains("private-"));
    }
}
