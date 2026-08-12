mod deepseek;
mod registry;
pub use deepseek::DeepSeek;
pub use registry::{ProviderInfo, ProviderRegistry};

use std::sync::Arc;

use async_trait::async_trait;
use tokio::sync::mpsc;

use crate::config::ProviderConfig;
use crate::message::{ChatOptions, ChatResponse, ChatStreamEvent, Message};

#[async_trait]
pub trait Provider: Send + Sync {
    /// 支持的 model 名，注册表据此注册路由
    fn models(&self) -> &'static [&'static str];

    /// model 为本次请求的 model 名（注册表路由 key），直接进入请求体
    async fn chat(
        &self,
        model: &str,
        context: Vec<Message>,
        options: &ChatOptions,
    ) -> anyhow::Result<ChatResponse>;

    /// 流式对话；默认实现退化为非流式（发送单个完整 Response 事件）
    async fn chat_stream(
        &self,
        model: &str,
        context: Vec<Message>,
        options: &ChatOptions,
        tx: mpsc::Sender<anyhow::Result<ChatStreamEvent>>,
    ) -> anyhow::Result<()> {
        let resp = self.chat(model, context, options).await?;
        tx.send(Ok(ChatStreamEvent::Response(resp)))
            .await
            .map_err(|e| anyhow::anyhow!("流通道已关闭: {e}"))?;
        Ok(())
    }
}

/// 已接入的供应商清单：[env 前缀, 构造器]。新增供应商在此加一行。
pub const PROVIDERS: &[(&str, fn(ProviderConfig) -> Arc<dyn Provider>)] = &[(
    "DEEPSEEK",
    |cfg| Arc::new(DeepSeek::new(cfg)),
)];
