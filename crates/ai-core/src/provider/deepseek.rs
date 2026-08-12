use std::sync::Mutex;

use anyhow::Context;
use async_trait::async_trait;
use tokio::sync::mpsc;

use crate::api::{post_json, post_stream};
use crate::config::ProviderConfig;
use crate::message::{
    ChatCompletionResponse, ChatOptions, ChatRequest, ChatResponse, ChatStreamEvent, Message,
    OutputItem, Usage,
};
use crate::provider::Provider;

const DEFAULT_BASE_URL: &str = "https://api.deepseek.com";

pub struct DeepSeek {
    /// 配置可变：记住用户习惯（default_model / default_effort 随请求更新）
    config: Mutex<ProviderConfig>,
}

impl DeepSeek {
    /// 支持的官方 model 列表，用于注册表自动注册
    pub const MODELS: &'static [&'static str] = &["deepseek-chat", "deepseek-reasoner"];

    /// 配置由上层（agent）在启动时加载一次后注入，provider 不感知配置来源
    pub fn new(config: ProviderConfig) -> Self {
        Self { config: Mutex::new(config) }
    }

    /// 记住用户习惯：请求的 model / effort 与配置不一致时更新配置
    fn apply_memory(cfg: &mut ProviderConfig, model: &str, options: &ChatOptions) {
        if cfg.default_model.as_deref() != Some(model) {
            cfg.default_model = Some(model.to_string());
        }
        if let Some(effort) = &options.reasoning_effort {
            if cfg.default_effort.as_deref() != Some(effort.as_str()) {
                cfg.default_effort = Some(effort.clone());
            }
        }
    }

    /// 应用记忆 + 提取凭证，返回 (api_key, base_url)
    fn request_ctx(&self, model: &str, options: &ChatOptions) -> anyhow::Result<(String, String)> {
        let mut cfg = self.config.lock().unwrap();
        Self::apply_memory(&mut cfg, model, options);
        let api_key = cfg
            .api_key
            .as_deref()
            .filter(|k| !k.is_empty())
            .context("DeepSeek 未配置 api_key")?
            .to_string();
        let base_url = cfg.base_url.clone().unwrap_or_else(|| DEFAULT_BASE_URL.into());
        Ok((api_key, base_url))
    }
}

#[async_trait]
impl Provider for DeepSeek {
    fn models(&self) -> &'static [&'static str] {
        Self::MODELS
    }

    async fn chat(
        &self,
        model: &str,
        context: Vec<Message>,
        options: &ChatOptions,
    ) -> anyhow::Result<ChatResponse> {
        let (api_key, base_url) = self.request_ctx(model, options)?;
        let url = format!("{}/chat/completions", base_url.trim_end_matches('/'));
        let resp: ChatCompletionResponse = post_json(
            &url,
            &api_key,
            &ChatRequest {
                model,
                messages: &context,
                options: options.clone(),
            },
        )
        .await?;
        Ok(resp.into_response()?)
    }

    async fn chat_stream(
        &self,
        model: &str,
        context: Vec<Message>,
        options: &ChatOptions,
        tx: mpsc::Sender<anyhow::Result<ChatStreamEvent>>,
    ) -> anyhow::Result<()> {
        let (api_key, base_url) = self.request_ctx(model, options)?;
        let mut opts = options.clone();
        opts.stream = true;
        let url = format!("{}/chat/completions", base_url.trim_end_matches('/'));

        let (chunk_tx, mut chunk_rx) = mpsc::channel::<serde_json::Value>(32);
        let req_model = model.to_string();
        let fetch = tokio::spawn(async move {
            post_stream(
                &url,
                &api_key,
                &ChatRequest {
                    model: &req_model,
                    messages: &context,
                    options: opts,
                },
                chunk_tx,
            )
            .await
        });

        let mut text = String::new();
        let mut usage = None;
        let mut id = String::new();
        let mut created = 0u64;
        while let Some(chunk) = chunk_rx.recv().await {
            if let Some(v) = chunk.get("id").and_then(|v| v.as_str()) {
                id = v.to_string();
            }
            if let Some(v) = chunk.get("created").and_then(|v| v.as_u64()) {
                created = v;
            }
            if let Some(delta) = chunk
                .pointer("/choices/0/delta/content")
                .and_then(|v| v.as_str())
            {
                if !delta.is_empty() {
                    text.push_str(delta);
                    if tx.send(Ok(ChatStreamEvent::Text(delta.to_string()))).await.is_err() {
                        break;
                    }
                }
            }
            if let Some(u) = chunk.get("usage") {
                usage = Some(Usage {
                    input_tokens: u.get("prompt_tokens").and_then(|v| v.as_u64()).unwrap_or(0),
                    output_tokens: u.get("completion_tokens").and_then(|v| v.as_u64()).unwrap_or(0),
                    total_tokens: u.get("total_tokens").and_then(|v| v.as_u64()).unwrap_or(0),
                    cached_tokens: None,
                    reasoning_tokens: None,
                });
            }
        }
        fetch.await.context("流式任务异常")??;

        if !tx.is_closed() {
            let resp = ChatResponse {
                id,
                object: "response".into(),
                created_at: created,
                status: "completed".into(),
                model: model.to_string(),
                output: vec![OutputItem::message(text)],
                usage,
            };
            let _ = tx.send(Ok(ChatStreamEvent::Response(resp))).await;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::get_provider_config;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::mpsc as std_mpsc;

    fn mock_config(base_url: &str) -> ProviderConfig {
        ProviderConfig {
            api_key: Some("test-key".into()),
            base_url: Some(base_url.into()),
            default_model: Some("mock-model".into()),
            default_effort: None,
        }
    }

    /// 起一个一次性 mock HTTP 服务器，返回 base_url 和捕获到的原始请求文本
    fn spawn_mock_server(response_body: &'static str) -> (String, std_mpsc::Receiver<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let (tx, rx) = std_mpsc::channel();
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

    #[test]
    fn apply_memory_updates_model_and_effort() {
        let mut cfg = mock_config("http://x");
        let opts = ChatOptions {
            reasoning_effort: Some("high".into()),
            ..Default::default()
        };
        DeepSeek::apply_memory(&mut cfg, "deepseek-reasoner", &opts);
        assert_eq!(cfg.default_model.as_deref(), Some("deepseek-reasoner"));
        assert_eq!(cfg.default_effort.as_deref(), Some("high"));

        // 相同值不覆盖
        DeepSeek::apply_memory(&mut cfg, "deepseek-reasoner", &ChatOptions::default());
        assert_eq!(cfg.default_model.as_deref(), Some("deepseek-reasoner"));
        assert_eq!(cfg.default_effort.as_deref(), Some("high"));
    }

    #[tokio::test]
    async fn chat_uses_requested_model_and_sends_correct_request() {
        let body =
            r#"{"choices":[{"message":{"role":"assistant","content":"你好，我是 DeepSeek"}}]}"#;
        let (base_url, rx) = spawn_mock_server(body);
        // 配置默认 model 是 mock-model，请求传 deepseek-reasoner：请求体必须是传的 model
        let resp = DeepSeek::new(mock_config(&base_url))
            .chat("deepseek-reasoner", vec![Message::user("hi")], &ChatOptions::default())
            .await
            .unwrap();
        assert_eq!(resp.text(), "你好，我是 DeepSeek");

        let req = rx.recv().unwrap();
        assert!(req.starts_with("POST /chat/completions HTTP/1.1"), "{req}");
        assert!(req.to_lowercase().contains("authorization: bearer test-key"), "{req}");
        assert!(req.contains(r#""model":"deepseek-reasoner""#), "{req}");
        assert!(req.contains(r#""role":"user""#), "{req}");
        assert!(req.contains(r#""stream":false"#), "{req}");
    }

    #[tokio::test]
    async fn chat_errors_without_api_key() {
        let err = DeepSeek::new(ProviderConfig::default())
            .chat("mock-model", vec![], &ChatOptions::default())
            .await
            .unwrap_err();
        assert!(err.to_string().contains("api_key"), "{err:?}");
    }

    #[tokio::test]
    async fn chat_stream_emits_text_events_and_final_response() {
        const SSE: &str = "data: {\"id\":\"x\",\"created\":1,\"choices\":[{\"delta\":{\"content\":\"你\"}}]}\n\n\
            data: {\"id\":\"x\",\"created\":1,\"choices\":[{\"delta\":{\"content\":\"好\"}}]}\n\n\
            data: {\"id\":\"x\",\"created\":1,\"choices\":[{\"delta\":{}}],\"finish_reason\":\"stop\"}\n\n\
            data: {\"usage\":{\"prompt_tokens\":1,\"completion_tokens\":2,\"total_tokens\":3}}\n\n\
            data: [DONE]\n\n";
        let (base_url, _rx) = spawn_mock_server(SSE);
        let (tx, mut rx) = mpsc::channel(16);
        DeepSeek::new(mock_config(&base_url))
            .chat_stream("mock-model", vec![Message::user("hi")], &ChatOptions::default(), tx)
            .await
            .unwrap();

        let mut texts = vec![];
        let mut final_resp = None;
        while let Some(ev) = rx.recv().await {
            match ev.unwrap() {
                ChatStreamEvent::Text(t) => texts.push(t),
                ChatStreamEvent::Response(r) => final_resp = Some(r),
            }
        }
        assert_eq!(texts, vec!["你".to_string(), "好".to_string()]);
        let resp = final_resp.expect("应有最终 Response 事件");
        assert_eq!(resp.text(), "你好");
        assert_eq!(resp.id, "x");
        assert_eq!(resp.usage.unwrap().total_tokens, 3);
    }

    /// 真实集成测试：读根目录 .env，向 DeepSeek 发起真实请求。
    /// 需要网络和有效 key，默认跳过，用 `cargo test -p ai-core -- --ignored` 运行。
    #[tokio::test]
    #[ignore = "需要真实 DEEPSEEK key 和网络"]
    async fn chat_with_root_env_hits_real_api() {
        let config = get_provider_config("DEEPSEEK").expect("从根目录 .env 读取配置失败");
        let resp = DeepSeek::new(config)
            .chat("deepseek-chat", vec![Message::user("用一句话介绍你自己")], &ChatOptions::default())
            .await
            .expect("请求 DeepSeek 失败");
        assert!(!resp.text().is_empty());
        eprintln!("回复: {}", resp.text());
    }

    #[tokio::test]
    #[ignore = "需要真实 DEEPSEEK key 和网络"]
    async fn chat_stream_with_root_env_hits_real_api() {
        let config = get_provider_config("DEEPSEEK").expect("从根目录 .env 读取配置失败");
        let (tx, mut rx) = mpsc::channel(64);
        DeepSeek::new(config)
            .chat_stream(
                "deepseek-chat",
                vec![Message::user("用一句话介绍你自己")],
                &ChatOptions::default(),
                tx,
            )
            .await
            .expect("流式请求失败");
        let mut texts = vec![];
        while let Some(ev) = rx.recv().await {
            if let ChatStreamEvent::Text(t) = ev.expect("流式事件错误") {
                texts.push(t);
            }
        }
        assert!(!texts.is_empty(), "未收到任何流式分片");
        eprintln!("流式分片数: {}, 合计: {}", texts.len(), texts.concat());
    }
}
