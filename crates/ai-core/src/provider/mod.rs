mod deepseek;
pub use deepseek::DeepSeek;

use async_trait::async_trait;

use crate::message::{Message, Response};

#[async_trait]
pub trait Provider {
    async fn chat(&self, messages: Vec<Message>) -> anyhow::Result<Response>;
}