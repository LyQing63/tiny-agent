use std::collections::HashMap;
use std::sync::Arc;

use super::Provider;

/// 按 model 名定位 provider 的注册表（Registry 模式）
#[derive(Default)]
pub struct ProviderRegistry {
    providers: HashMap<String, Arc<dyn Provider>>,
}

impl ProviderRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// 注册 model → provider 的映射；同一 provider 可注册多个 model
    pub fn register(&mut self, model: impl Into<String>, provider: Arc<dyn Provider>) {
        self.providers.insert(model.into(), provider);
    }

    pub fn get(&self, model: &str) -> Option<&dyn Provider> {
        self.providers.get(model).map(|p| p.as_ref())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_trait::async_trait;
    use crate::message::{Message, Response};

    struct FakeProvider;

    #[async_trait]
    impl Provider for FakeProvider {
        fn models(&self) -> &'static [&'static str] {
            &["fake-model"]
        }

        async fn chat(&self, _messages: Vec<Message>) -> anyhow::Result<Response> {
            Ok(Response::new("fake"))
        }
    }

    #[tokio::test]
    async fn routes_by_model() {
        let mut reg = ProviderRegistry::new();
        reg.register("fake-model", Arc::new(FakeProvider));

        let resp = reg.get("fake-model").unwrap().chat(vec![]).await.unwrap();
        assert_eq!(resp.text(), "fake");

        assert!(reg.get("unknown-model").is_none());
    }
}
