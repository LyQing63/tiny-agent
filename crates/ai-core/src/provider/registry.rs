use std::collections::HashMap;
use std::sync::Arc;

use super::Provider;

/// 按 model 名定位 provider 的注册表（Registry 模式）
#[derive(Default)]
pub struct ProviderRegistry {
    /// model → provider 实例（路由表）
    routes: HashMap<String, Arc<dyn Provider>>,
    /// 供应商名 → 可路由的 models（用于列举）
    providers: HashMap<String, Vec<String>>,
}

impl ProviderRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// 注册供应商：name + models + provider 实例；所有 model 均可路由到该 provider
    pub fn register(&mut self, name: &str, models: Vec<String>, provider: Arc<dyn Provider>) {
        for m in &models {
            self.routes.insert(m.clone(), Arc::clone(&provider));
        }
        self.providers.insert(name.to_string(), models);
    }

    pub fn get(&self, model: &str) -> Option<&dyn Provider> {
        self.routes.get(model).map(|p| p.as_ref())
    }

    pub fn get_arc(&self, model: &str) -> Option<Arc<dyn Provider>> {
        self.routes.get(model).cloned()
    }

    /// 可用供应商清单：名称 + 可路由的 models
    pub fn providers(&self) -> Vec<ProviderInfo> {
        self.providers
            .iter()
            .map(|(name, models)| ProviderInfo { name: name.clone(), models: models.clone() })
            .collect()
    }
}

#[derive(Debug, Clone)]
pub struct ProviderInfo {
    pub name: String,
    pub models: Vec<String>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_trait::async_trait;
    use crate::message::{ChatOptions, ChatResponse, Message};

    struct FakeProvider;

    #[async_trait]
    impl Provider for FakeProvider {
        fn models(&self) -> &'static [&'static str] {
            &["fake-model"]
        }

        async fn chat(
            &self,
            _model: &str,
            _context: Vec<Message>,
            _options: &ChatOptions,
        ) -> anyhow::Result<ChatResponse> {
            Ok(ChatResponse::new("fake"))
        }
    }

    #[tokio::test]
    async fn routes_by_model_and_lists() {
        let mut reg = ProviderRegistry::new();
        reg.register("fake", vec!["fake-model".into()], Arc::new(FakeProvider));

        let resp = reg
            .get("fake-model")
            .unwrap()
            .chat("fake-model", vec![], &ChatOptions::default())
            .await
            .unwrap();
        assert_eq!(resp.text(), "fake");
        assert!(reg.get("unknown-model").is_none());

        let info = reg.providers();
        assert_eq!(info.len(), 1);
        assert_eq!(info[0].name, "fake");
        assert_eq!(info[0].models, vec!["fake-model"]);
    }

    #[tokio::test]
    async fn default_chat_stream_falls_back_to_chat() {
        use crate::message::ChatStreamEvent;
        use tokio::sync::mpsc;

        let mut reg = ProviderRegistry::new();
        reg.register("fake", vec!["fake-model".into()], Arc::new(FakeProvider));
        let provider = reg.get_arc("fake-model").unwrap();

        let (tx, mut rx) = mpsc::channel(4);
        provider
            .chat_stream("fake-model", vec![], &ChatOptions::default(), tx)
            .await
            .unwrap();
        match rx.recv().await.unwrap().unwrap() {
            ChatStreamEvent::Response(r) => assert_eq!(r.text(), "fake"),
            other => panic!("预期单个 Response 事件，得到 {other:?}"),
        }
    }
}
