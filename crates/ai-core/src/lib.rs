pub mod api;
pub mod auth;
pub mod config;
pub mod message;
pub mod provider;

use std::sync::{Arc, OnceLock};

use anyhow::Context;
use config::get_provider_config;
use message::{Message, Response};
use provider::ProviderRegistry;

static REGISTRY: OnceLock<ProviderRegistry> = OnceLock::new();

/// 唯一入口（Facade）：按 model 自动路由到对应 provider 进行 chat。
/// 注册表在首次调用时从环境配置懒构建一次，后续调用零开销。
pub async fn simple_chat(model: &str, messages: Vec<Message>) -> anyhow::Result<Response> {
    let registry = REGISTRY.get_or_init(build_registry);
    registry
        .get(model)
        .context(format!("未注册的 model: {model}"))?
        .chat(messages)
        .await
}

/// 扫描已配置的供应商，构建 model → provider 注册表
fn build_registry() -> ProviderRegistry {
    let mut reg = ProviderRegistry::new();
    for (name, build) in provider::PROVIDERS {
        let Some(cfg) = get_provider_config(name) else { continue };
        if cfg.api_key.as_deref().is_none_or(str::is_empty) {
            continue;
        }
        let default_model = cfg.default_model.clone();
        let provider = build(cfg);
        for &model in provider.models() {
            reg.register(model, Arc::clone(&provider));
        }
        // 配置里的 default_model 也注册（可能是未列入 models 的模型）
        if let Some(m) = default_model.filter(|m| !m.is_empty()) {
            reg.register(m, provider);
        }
    }
    reg
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn simple_chat_rejects_unregistered_model() {
        let err = simple_chat("no-such-model", vec![]).await.unwrap_err();
        assert!(err.to_string().contains("no-such-model"), "{err:?}");
    }

    #[tokio::test]
    #[ignore = "需要真实 key 和网络"]
    async fn simple_chat_with_root_env_hits_real_api() {
        let resp = simple_chat("deepseek-v4-flash", vec![Message::user("用一句话介绍你自己")])
            .await
            .expect("simple_chat 全链路失败");
        assert!(!resp.text().is_empty());
        eprintln!("回复: {}", resp.text());
    }
}
