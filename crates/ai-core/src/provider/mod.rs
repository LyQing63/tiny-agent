mod deepseek;
mod registry;
pub use deepseek::DeepSeek;
pub use registry::ProviderRegistry;

use std::sync::Arc;

use async_trait::async_trait;
use crate::config::ProviderConfig;

use crate::message::{Message, Response};

#[async_trait]
pub trait Provider: Send + Sync {
    /// 支持的 model 名，注册表据此注册路由
    fn models(&self) -> &'static [&'static str];

    async fn chat(&self, messages: Vec<Message>) -> anyhow::Result<Response>;
}

/// 已接入的供应商清单：[env 前缀, 构造器]。新增供应商在此加一行。
pub const PROVIDERS: &[(&str, fn(ProviderConfig) -> Arc<dyn Provider>)] = &[(
    "DEEPSEEK",
    |cfg| Arc::new(DeepSeek::new(cfg)),
)];