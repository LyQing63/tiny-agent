use anyhow::Context;
use async_trait::async_trait;

use crate::api::post_json;
use crate::config::ProviderConfig;
use crate::message::{ChatRequest, ChatResponse, Message, Response};
use crate::provider::Provider;

const DEFAULT_BASE_URL: &str = "https://api.deepseek.com";
const DEFAULT_MODEL: &str = "deepseek-chat";

pub struct DeepSeek {
    config: ProviderConfig,
}

impl DeepSeek {
    /// 支持的官方 model 列表，用于注册表自动注册
    pub const MODELS: &'static [&'static str] = &["deepseek-chat", "deepseek-reasoner"];

    /// 配置由上层（agent）在启动时加载一次后注入，provider 不感知配置来源
    pub fn new(config: ProviderConfig) -> Self {
        Self { config }
    }
}

#[async_trait]
impl Provider for DeepSeek {
    fn models(&self) -> &'static [&'static str] {
        Self::MODELS
    }

    async fn chat(&self, messages: Vec<Message>) -> anyhow::Result<Response> {
        let api_key = self
            .config
            .api_key
            .as_deref()
            .filter(|k| !k.is_empty())
            .context("DeepSeek 未配置 api_key")?;
        let base_url = self.config.base_url.as_deref().unwrap_or(DEFAULT_BASE_URL);
        let model = self.config.default_model.as_deref().unwrap_or(DEFAULT_MODEL);

        let url = format!("{}/chat/completions", base_url.trim_end_matches('/'));
        let resp: ChatResponse = post_json(
            &url,
            api_key,
            &ChatRequest { model, messages: &messages },
        )
        .await?;
        Ok(resp.into_response()?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::get_provider_config;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::mpsc;

    fn mock_config(base_url: &str) -> ProviderConfig {
        ProviderConfig {
            api_key: Some("test-key".into()),
            base_url: Some(base_url.into()),
            default_model: Some("mock-model".into()),
            default_effort: None,
        }
    }

    /// 起一个一次性 mock HTTP 服务器，返回 base_url 和捕获到的原始请求文本
    fn spawn_mock_server(response_body: &'static str) -> (String, mpsc::Receiver<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut buf = Vec::new();
            let mut chunk = [0u8; 4096];
            loop {
                let n = stream.read(&mut chunk).unwrap();
                if n == 0 {
                    break;
                }
                buf.extend_from_slice(&chunk[..n]);
                if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                    let header = String::from_utf8_lossy(&buf[..pos]).to_lowercase();
                    let content_len = header
                        .lines()
                        .find_map(|l| l.strip_prefix("content-length:"))
                        .and_then(|v| v.trim().parse::<usize>().ok())
                        .unwrap_or(0);
                    if buf.len() >= pos + 4 + content_len {
                        break;
                    }
                }
            }
            let _ = tx.send(String::from_utf8_lossy(&buf).into_owned());
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                response_body.len(),
                response_body
            );
            let _ = stream.write_all(resp.as_bytes());
            let _ = stream.flush();
        });
        (format!("http://{addr}/"), rx)
    }

    #[tokio::test]
    async fn chat_sends_correct_request_and_parses_response() {
        let body =
            r#"{"choices":[{"message":{"role":"assistant","content":"你好，我是 DeepSeek"}}]}"#;
        let (base_url, rx) = spawn_mock_server(body);
        let resp = DeepSeek::new(mock_config(&base_url))
            .chat(vec![Message::user("hi")])
            .await
            .unwrap();
        assert_eq!(resp.text(), "你好，我是 DeepSeek");

        let req = rx.recv().unwrap();
        assert!(req.starts_with("POST /chat/completions HTTP/1.1"), "{req}");
        assert!(req.to_lowercase().contains("authorization: bearer test-key"), "{req}");
        assert!(req.contains(r#""model":"mock-model""#), "{req}");
        assert!(req.contains(r#""role":"user""#), "{req}");
    }

    #[tokio::test]
    async fn chat_errors_without_api_key() {
        let err = DeepSeek::new(ProviderConfig::default())
            .chat(vec![])
            .await
            .unwrap_err();
        assert!(err.to_string().contains("api_key"), "{err:?}");
    }

    /// 真实集成测试：读根目录 .env，向 DeepSeek 发起真实请求。
    /// 需要网络和有效 key，默认跳过，用 `cargo test -p ai-core -- --ignored` 运行。
    #[tokio::test]
    #[ignore = "需要真实 DEEPSEEK key 和网络"]
    async fn chat_with_root_env_hits_real_api() {
        let config = get_provider_config("DEEPSEEK").expect("从根目录 .env 读取配置失败");
        let resp = DeepSeek::new(config)
            .chat(vec![Message::user("用一句话介绍你自己")])
            .await
            .expect("请求 DeepSeek 失败");
        assert!(!resp.text().is_empty());
        eprintln!("DeepSeek 回复: {}", resp.text());
    }
}
