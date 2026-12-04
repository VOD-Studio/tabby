use std::{io, time::Duration};

use clap::Args;
use serde_json::{Value, json};
use tokio::time::{Instant, timeout_at};

use crate::{
    api::{
        error::ApiError,
        models::{LogKind, LogLevel},
        stream::{Event, Reader, Stream},
    },
    config::Settings,
};

use super::{Error, Result, print};

#[derive(Debug, Args)]
pub struct Logs {
    /// 日志等级
    #[arg(long, default_value = "info", value_parser = parse_level)]
    pub level: LogLevel,
    #[command(flatten)]
    pub sampling: Sampling,
}

fn parse_level(value: &str) -> std::result::Result<LogLevel, &'static str> {
    LogLevel::parse(value).ok_or("请使用 debug、info、warning 或 error")
}

#[derive(Debug, Args)]
pub struct Sampling {
    /// 每条事件输出一行 JSON，持续读取至退出或达到指定上限
    #[arg(long)]
    pub follow: bool,
    /// 最多读取的事件数
    #[arg(long, value_parser = clap::value_parser!(u32).range(1..))]
    limit: Option<u32>,
    /// 最长读取时间（秒）
    #[arg(long, value_parser = clap::value_parser!(u32).range(1..))]
    timeout_secs: Option<u32>,
}

impl Sampling {
    pub(super) async fn run(
        self,
        settings: &Settings,
        stream: Stream,
        level: LogLevel,
    ) -> Result<Value> {
        self.collect(settings, stream, level, |event| {
            print(
                &json!({ "ok": true, "event": { "stream": stream.path(), "data": event } }),
                true,
            )
        })
        .await
    }

    async fn collect(
        self,
        settings: &Settings,
        stream: Stream,
        level: LogLevel,
        mut emit: impl FnMut(&Value) -> io::Result<()>,
    ) -> Result<Value> {
        let limit = self
            .limit
            .or_else(|| (!self.follow).then_some(if stream == Stream::Logs { 20 } else { 1 }));
        let deadline = self
            .timeout_secs
            .or_else(|| (!self.follow).then_some(5))
            .map(|secs| Instant::now() + Duration::from_secs(u64::from(secs)));
        let connect = Reader::connect(&settings.url, settings.secret.as_deref(), stream, level);
        let mut reader = match deadline {
            Some(deadline) => timeout_at(deadline, connect)
                .await
                .map_err(|_| ApiError::Timeout)??,
            None => connect.await?,
        };
        let mut count = 0_u64;
        let mut events = Vec::new();
        while limit.is_none_or(|limit| count < u64::from(limit)) {
            let event = match deadline {
                Some(deadline) => {
                    let Ok(event) = timeout_at(deadline, reader.read()).await else {
                        break;
                    };
                    event?
                }
                None => reader.read().await?,
            };
            let Some(event) = event.and_then(event_value) else {
                break;
            };
            if self.follow {
                match emit(&event) {
                    Ok(()) => {}
                    Err(err) if err.kind() == io::ErrorKind::BrokenPipe => break,
                    Err(err) => {
                        return Err(Error::new("OUTPUT_ERROR", format!("无法输出事件：{err}")));
                    }
                }
            } else {
                events.push(event);
            }
            count += 1;
        }
        if self.follow {
            Ok(json!({ "stream": stream.path(), "count": count }))
        } else {
            Ok(json!({ "stream": stream.path(), "events": events }))
        }
    }
}

fn event_value(event: Event) -> Option<Value> {
    Some(match event {
        Event::Traffic(frame) => json!(frame),
        Event::Memory(frame) => json!(frame),
        Event::Connections(frame) => json!(frame),
        Event::Log(frame) => {
            let kind = match &frame.kind {
                LogKind::Level(level) => level.name(),
                LogKind::Other(name) => name,
            };
            json!({ "type": kind, "payload": frame.payload })
        }
        Event::Connected | Event::Disconnected => return None,
    })
}

#[cfg(test)]
mod tests {
    use futures_util::SinkExt;
    use tokio::net::TcpListener;
    use tokio_tungstenite::{
        accept_hdr_async,
        tungstenite::{
            Message,
            handshake::server::{Request, Response},
        },
    };

    use super::*;
    use crate::config::{Config, Overrides};

    // The WebSocket library requires an HTTP response in the error variant.
    #[allow(clippy::result_large_err)]
    #[tokio::test]
    async fn follows_authenticated_logs_and_stops_at_the_requested_limit() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let settings = Config::default()
            .resolve(&Overrides {
                url: Some(format!("http://{}", listener.local_addr().unwrap())),
                secret: Some("secret+part".to_owned()),
                ..Overrides::default()
            })
            .unwrap();
        let server = tokio::spawn(async move {
            let (socket, _) = listener.accept().await.unwrap();
            let mut socket = accept_hdr_async(socket, |request: &Request, response: Response| {
                assert_eq!(
                    request.uri().path_and_query().unwrap().as_str(),
                    "/logs?level=warning&token=secret%2Bpart"
                );
                Ok(response)
            })
            .await
            .unwrap();
            for text in [
                "invalid",
                r#"{"type":"warning","payload":"first"}"#,
                r#"{"type":"warning","payload":"second"}"#,
            ] {
                socket.send(Message::Text(text.into())).await.unwrap();
            }
        });
        let options = Sampling {
            follow: true,
            limit: Some(2),
            timeout_secs: Some(2),
        };
        let mut events = Vec::new();

        let result = options
            .collect(&settings, Stream::Logs, LogLevel::Warning, |event| {
                events.push(event.clone());
                Ok(())
            })
            .await
            .unwrap();

        server.await.unwrap();
        assert_eq!(result, json!({ "stream": "logs", "count": 2 }));
        assert_eq!(events[0], json!({ "type": "warning", "payload": "first" }));
        assert_eq!(events[1], json!({ "type": "warning", "payload": "second" }));
    }
}
