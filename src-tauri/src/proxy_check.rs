use crate::settings::Proxy;
use reqwest::{Client, StatusCode, redirect::Policy};
use serde::Serialize;
use std::{error::Error, io, time::Duration};
use tokio::{net::TcpStream, time::timeout};

const ENDPOINT: &str = "https://api.openai.com/v1/models";
const TCP_TIMEOUT: Duration = Duration::from_secs(3);
const HTTP_TIMEOUT: Duration = Duration::from_secs(8);

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Tone {
    Neutral,
    Working,
    Success,
    Warning,
    Error,
}

#[derive(Clone, Debug, Serialize)]
pub struct Status {
    pub text: String,
    pub tone: Tone,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

impl Status {
    pub fn new(text: impl Into<String>, tone: Tone) -> Self {
        Self {
            text: text.into(),
            tone,
            detail: None,
        }
    }

    pub fn failure(text: impl Into<String>, detail: String) -> Self {
        Self {
            text: text.into(),
            tone: Tone::Error,
            detail: Some(detail),
        }
    }
}

#[derive(Clone, Serialize)]
pub struct ResultStatus {
    pub tcp: Status,
    pub http: Status,
}

impl ResultStatus {
    pub fn idle() -> Self {
        Self {
            tcp: Status::new("待检测", Tone::Neutral),
            http: Status::new("待检测", Tone::Neutral),
        }
    }

    pub fn checking() -> Self {
        Self {
            tcp: Status::new("检测中…", Tone::Working),
            http: Status::new("等待端口检测", Tone::Neutral),
        }
    }
}

pub async fn check(proxy: Proxy) -> ResultStatus {
    check_at(proxy, ENDPOINT, TCP_TIMEOUT, HTTP_TIMEOUT).await
}

async fn check_at(
    proxy: Proxy,
    endpoint: &str,
    tcp_timeout: Duration,
    http_timeout: Duration,
) -> ResultStatus {
    let host = proxy.host();
    let tcp_failure =
        match timeout(tcp_timeout, TcpStream::connect((host.as_str(), proxy.port))).await {
            Ok(Ok(_)) => None,
            Ok(Err(error)) => Some(tcp_error(&error)),
            Err(_) => Some("连接超时".into()),
        };
    if let Some(error) = tcp_failure {
        return ResultStatus {
            tcp: Status::new(error, Tone::Error),
            http: Status::new("等待端口连通", Tone::Neutral),
        };
    }

    let http = match proxy_client(&proxy, http_timeout) {
        Ok(client) => match client.get(endpoint).send().await {
            Ok(response) => response_status(response.status()),
            Err(error) => http_error(&error),
        },
        Err(error) => http_error(&error),
    };
    ResultStatus {
        tcp: Status::new("可达", Tone::Success),
        http,
    }
}

fn proxy_client(proxy: &Proxy, deadline: Duration) -> Result<Client, reqwest::Error> {
    Client::builder()
        .tls_backend_native()
        .redirect(Policy::none())
        .no_proxy()
        .proxy(reqwest::Proxy::all(proxy.address())?)
        .timeout(deadline)
        .build()
}

fn tcp_error(error: &io::Error) -> String {
    match (error.kind(), error.raw_os_error()) {
        (io::ErrorKind::ConnectionRefused, _) => "连接被拒绝".into(),
        (io::ErrorKind::TimedOut, _) => "连接超时".into(),
        (_, Some(11001 | 11004)) => "无法解析代理主机".into(),
        _ => format!("连接失败（{error}）"),
    }
}

fn response_status(status: StatusCode) -> Status {
    if status.is_success() || status == StatusCode::UNAUTHORIZED {
        Status::new("通过（测试地址已响应）", Tone::Success)
    } else {
        Status::new(format!("失败（HTTP {}）", status.as_u16()), Tone::Error)
    }
}

fn http_error(error: &reqwest::Error) -> Status {
    if error.is_timeout() {
        return Status::new("请求超时", Tone::Error);
    }
    let mut source: Option<&(dyn Error + 'static)> = Some(error);
    let mut reason = "无法通过代理访问测试地址";
    while let Some(cause) = source {
        // reqwest exposes CONNECT failures in its error chain. The loopback tests exercise
        // the actual messages from the pinned transport for 407 and rejected tunnels.
        let description = cause.to_string();
        if description == "tunnel error: proxy authorization required" {
            reason = "代理要求身份验证";
            break;
        }
        if description.starts_with("tunnel error:") {
            reason = "代理拒绝建立 HTTPS 隧道";
            break;
        }
        if cause.is::<native_tls::Error>() {
            reason = "TLS 握手失败";
            break;
        }
        source = cause.source();
    }
    Status::new(format!("失败（{reason}）"), Tone::Error)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::{Draft, Settings};
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpListener,
    };

    #[tokio::test]
    async fn distinguishes_proxy_authentication_tunnel_rejection_and_http_timeout() {
        for (reply, expected) in [
            (
                Some("HTTP/1.1 407 Proxy Authentication Required\r\n\r\n"),
                "失败（代理要求身份验证）",
            ),
            (
                Some("HTTP/1.1 403 Forbidden\r\n\r\n"),
                "失败（代理拒绝建立 HTTPS 隧道）",
            ),
            (None, "请求超时"),
        ] {
            let server = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
            let mut draft = Draft::from(&Settings::default());
            draft.port = server.local_addr().unwrap().port().to_string();
            let fixture = tokio::spawn(async move {
                let (probe, _) = server.accept().await.unwrap();
                drop(probe);
                let (mut tunnel, _) = server.accept().await.unwrap();
                let mut headers = Vec::new();
                while !headers.ends_with(b"\r\n\r\n") && headers.len() < 8192 {
                    headers.push(tunnel.read_u8().await.unwrap());
                }
                assert!(headers.starts_with(b"CONNECT api.openai.com:443 "));
                if let Some(reply) = reply {
                    tunnel.write_all(reply.as_bytes()).await.unwrap();
                } else {
                    let _ = tunnel.read_u8().await;
                }
            });
            let result = check_at(
                draft.proxy().unwrap(),
                ENDPOINT,
                Duration::from_secs(2),
                Duration::from_millis(500),
            )
            .await;
            assert_eq!(result.tcp.tone, Tone::Success);
            assert_eq!(result.http.text, expected);
            timeout(Duration::from_secs(2), fixture)
                .await
                .unwrap()
                .unwrap();
        }
    }

    #[test]
    fn unauthenticated_https_response_still_proves_connectivity() {
        assert_eq!(
            response_status(StatusCode::UNAUTHORIZED).tone,
            Tone::Success
        );
        assert_eq!(response_status(StatusCode::OK).tone, Tone::Success);
        assert_eq!(response_status(StatusCode::FORBIDDEN).tone, Tone::Error);
    }
}
