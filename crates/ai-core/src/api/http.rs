use std::sync::LazyLock;
use std::time::Duration;

use anyhow::Context;
use serde::de::DeserializeOwned;
use serde::Serialize;
use tokio::sync::mpsc;

/// 最大请求尝试次数（含首次）
const MAX_ATTEMPTS: u32 = 5;
/// 退避基数（指数增长：500ms → 1s → 2s → 4s → 8s）
const BACKOFF_BASE_MS: u64 = 500;

static CLIENT: LazyLock<reqwest::Client> = LazyLock::new(|| {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(60))
        .build()
        .expect("构建 HTTP client 失败")
});

/// 流式连接不设整体超时：SSE 可能持续超过 60s，终止由调用方控制
static STREAM_CLIENT: LazyLock<reqwest::Client> = LazyLock::new(|| {
    reqwest::Client::builder()
        .build()
        .expect("构建流式 HTTP client 失败")
});

/// 发送带 Bearer 认证的 JSON POST 请求，自动退避重试（最多 5 次），解析 JSON 响应。
pub async fn post_json<B, R>(url: &str, api_key: &str, body: &B) -> anyhow::Result<R>
where
    B: Serialize,
    R: DeserializeOwned,
{
    let resp = send_with_retry(url, api_key, body, &CLIENT).await?;
    resp.json::<R>().await.context("响应 JSON 解析失败")
}

/// 发送带 Bearer 认证的 JSON POST 流式请求（SSE），每条 data 负载经 tx 送出。
/// 重试仅覆盖「发送 + 状态校验」阶段；数据开始流动后中途错误直接返回（重试会重复已发事件）。
/// 需在 tokio runtime 内调用。
pub async fn post_stream<B: Serialize>(
    url: &str,
    api_key: &str,
    body: &B,
    tx: mpsc::Sender<serde_json::Value>,
) -> anyhow::Result<()> {
    let mut resp = send_with_retry(url, api_key, body, &STREAM_CLIENT).await?;

    let mut buf = Vec::new();
    let mut done = false;
    while !done {
        match resp.chunk().await.context("读取流失败")? {
            Some(chunk) => {
                // SSE 规范允许 \r\n，统一去掉 \r 简化解析
                buf.extend(chunk.iter().copied().filter(|&b| b != b'\r'));
                done = emit_sse_events(&mut buf, &tx).await?;
            }
            None => break,
        }
    }
    Ok(())
}

/// 统一请求执行器：发送 + 状态校验，失败按退避策略重试。
/// 可重试：传输错误、429、5xx；其余 4xx 为客户端错误，直接返回。
async fn send_with_retry<B: Serialize>(
    url: &str,
    api_key: &str,
    body: &B,
    client: &reqwest::Client,
) -> anyhow::Result<reqwest::Response> {
    for attempt in 1..=MAX_ATTEMPTS {
        match client
            .post(url)
            .bearer_auth(api_key)
            .json(body)
            .send()
            .await
        {
            Ok(resp) if resp.status().is_success() => return Ok(resp),
            Ok(resp) => {
                let status = resp.status();
                let retry_after = resp
                    .headers()
                    .get(reqwest::header::RETRY_AFTER)
                    .and_then(|v| v.to_str().ok())
                    .map(str::to_string);
                let body_text = resp.text().await.unwrap_or_default();
                if !is_retryable(status) || attempt == MAX_ATTEMPTS {
                    return Err(anyhow::anyhow!("供应商返回 {status}: {body_text}"));
                }
                tokio::time::sleep(backoff_delay(attempt, retry_after.as_deref())).await;
            }
            Err(e) => {
                if attempt == MAX_ATTEMPTS {
                    return Err(e).context(format!("请求失败（已尝试 {MAX_ATTEMPTS} 次）"));
                }
                tokio::time::sleep(backoff_delay(attempt, None)).await;
            }
        }
    }
    unreachable!()
}

/// 429 / 5xx 可重试
fn is_retryable(status: reqwest::StatusCode) -> bool {
    status == reqwest::StatusCode::TOO_MANY_REQUESTS || status.is_server_error()
}

/// 指数退避：500ms * 2^(attempt-1)，上限 8s；Retry-After 头（秒）优先
fn backoff_delay(attempt: u32, retry_after: Option<&str>) -> Duration {
    if let Some(secs) = retry_after.and_then(|v| v.trim().parse::<u64>().ok()) {
        return Duration::from_secs(secs.min(30));
    }
    Duration::from_millis(BACKOFF_BASE_MS * 2u32.pow(attempt.saturating_sub(1).min(4)) as u64)
}

/// 从 SSE 缓冲区提取完整事件块，解析 data 负载发送；返回是否遇到 [DONE]
async fn emit_sse_events(
    buf: &mut Vec<u8>,
    tx: &mpsc::Sender<serde_json::Value>,
) -> anyhow::Result<bool> {
    let mut consumed = 0;
    let mut done = false;
    while let Some(pos) = buf[consumed..].windows(2).position(|w| w == b"\n\n") {
        let end = consumed + pos;
        let block = &buf[consumed..end];
        consumed = end + 2;
        for line in block.split(|&b| b == b'\n') {
            if let Some(payload) = line.strip_prefix(b"data:") {
                let payload = std::str::from_utf8(payload)
                    .context("SSE data 非 UTF-8")?
                    .trim();
                if payload == "[DONE]" {
                    done = true;
                } else if !payload.is_empty() {
                    let value = serde_json::from_str(payload).context("SSE data 解析失败")?;
                    if tx.send(value).await.is_err() {
                        return Ok(true); // 接收端已关闭，终止
                    }
                }
            }
        }
        if done {
            break;
        }
    }
    if consumed > 0 {
        buf.drain(..consumed);
    }
    Ok(done)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    /// mock 服务器：按序响应 status/body 列表，捕获每个请求
    fn spawn_status_mock(
        responses: &'static [(&'static str, &'static str)],
    ) -> (String, std::sync::mpsc::Receiver<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for (status, body) in responses {
                let (mut stream, _) = listener.accept().unwrap();
                let mut buf = Vec::new();
                let mut chunk = [0u8; 4096];
                loop {
                    let n = stream.read(&mut chunk).unwrap();
                    if n == 0 {
                        break;
                    }
                    buf.extend_from_slice(&chunk[..n]);
                    if buf.windows(4).any(|w| w == b"\r\n\r\n") {
                        break; // 请求头读完即可响应
                    }
                }
                let _ = tx.send(String::from_utf8_lossy(&buf).into_owned());
                let resp = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(resp.as_bytes());
                let _ = stream.flush();
            }
        });
        (format!("http://{addr}/"), rx)
    }

    #[tokio::test]
    async fn retries_on_5xx_then_succeeds() {
        let (url, rx) = spawn_status_mock(&[
            ("503 Service Unavailable", r#"{"error":"busy"}"#),
            ("200 OK", r#"{"ok":true}"#),
        ]);
        let resp: serde_json::Value = post_json(&url, "k", &serde_json::json!({"a": 1}))
            .await
            .unwrap();
        assert_eq!(resp["ok"], true);
        assert_eq!(rx.try_iter().count(), 2, "503 应触发一次重试");
    }

    #[tokio::test]
    async fn no_retry_on_4xx() {
        let (url, rx) = spawn_status_mock(&[("400 Bad Request", r#"{"error":"bad"}"#)]);
        let err = post_json::<_, serde_json::Value>(&url, "k", &serde_json::json!({"a": 1}))
            .await
            .unwrap_err();
        assert!(err.to_string().contains("400"), "{err:?}");
        assert_eq!(rx.try_iter().count(), 1, "4xx 不应重试");
    }

    #[tokio::test]
    async fn sse_events_parse_and_stop_on_done() {
        let (tx, mut rx) = mpsc::channel(16);
        let mut buf = br#"data: {"a":1}

data: {"b":2}

data: [DONE]

"#
        .to_vec();
        let done = emit_sse_events(&mut buf, &tx).await.unwrap();
        assert!(done);
        assert!(buf.is_empty(), "已消费的缓冲应被清空: {buf:?}");

        let first = rx.recv().await.unwrap();
        assert_eq!(first["a"], 1);
        let second = rx.recv().await.unwrap();
        assert_eq!(second["b"], 2);
        drop(tx); // 关闭发送端，否则 recv 永远等不到 None
        assert!(rx.recv().await.is_none());
    }
}
