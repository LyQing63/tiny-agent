pub mod api;
pub mod auth;
pub mod config;
pub mod message;
pub mod provider;

use std::sync::{OnceLock, RwLock};

use anyhow::Context;
use config::{get_provider_config, ProviderConfig};
use message::{ChatOptions, ChatResponse, ChatStreamEvent, Message};
use provider::{ProviderInfo, ProviderRegistry};
use tokio::sync::mpsc;

static REGISTRY: OnceLock<RwLock<ProviderRegistry>> = OnceLock::new();

fn registry() -> &'static RwLock<ProviderRegistry> {
    REGISTRY.get_or_init(|| RwLock::new(build_registry()))
}

/// 门面入口：按 model 路由到对应 provider 发起一次完整对话
pub async fn simple_chat(
    model: &str,
    context: Vec<Message>,
    options: ChatOptions,
) -> anyhow::Result<ChatResponse> {
    let provider = registry()
        .read()
        .unwrap()
        .get_arc(model)
        .context(format!("未注册的 model: {model}"))?;
    provider.chat(model, context, &options).await
}

/// 门面入口（流式）：返回事件通道。需在 tokio runtime 内调用。
/// 事件流以 `ChatStreamEvent::Response`（含 usage）收尾。
pub async fn simple_chat_stream(
    model: &str,
    context: Vec<Message>,
    options: ChatOptions,
) -> anyhow::Result<mpsc::Receiver<anyhow::Result<ChatStreamEvent>>> {
    let provider = registry()
        .read()
        .unwrap()
        .get_arc(model)
        .context(format!("未注册的 model: {model}"))?;
    let (tx, rx) = mpsc::channel(64);
    let model = model.to_string();
    tokio::spawn(async move { provider.chat_stream(&model, context, &options, tx).await });
    Ok(rx)
}

/// 动态注册供应商：name 需已在 PROVIDERS 中登记，config 提供运行期配置
pub fn register_provider(name: &str, config: ProviderConfig) -> anyhow::Result<()> {
    let Some((_, build)) = provider::PROVIDERS.iter().find(|(n, _)| *n == name) else {
        return Err(anyhow::anyhow!("未知供应商: {name}，请先在 PROVIDERS 中登记"));
    };
    if config.api_key.as_deref().is_none_or(str::is_empty) {
        return Err(anyhow::anyhow!("{name} 缺少 api_key"));
    }
    let default_model = config.default_model.clone();
    let provider = build(config);
    let mut models: Vec<String> = provider.models().iter().map(|m| m.to_string()).collect();
    if let Some(m) = default_model.filter(|m| !m.is_empty()) {
        if !models.contains(&m) {
            models.push(m);
        }
    }
    registry().write().unwrap().register(name, models, provider);
    Ok(())
}

/// 可用供应商清单：名称 + 可路由 models
pub fn list_providers() -> Vec<ProviderInfo> {
    registry().read().unwrap().providers()
}

/// 扫描已配置的供应商（env 有非空 key），构建 model → provider 注册表
fn build_registry() -> ProviderRegistry {
    let mut reg = ProviderRegistry::new();
    for (name, build) in provider::PROVIDERS {
        let Some(cfg) = get_provider_config(name) else { continue };
        if cfg.api_key.as_deref().is_none_or(str::is_empty) {
            continue;
        }
        let default_model = cfg.default_model.clone();
        let provider = build(cfg);
        let mut models: Vec<String> = provider.models().iter().map(|m| m.to_string()).collect();
        if let Some(m) = default_model.filter(|m| !m.is_empty()) {
            if !models.contains(&m) {
                models.push(m);
            }
        }
        reg.register(name, models, provider);
    }
    reg
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn simple_chat_rejects_unregistered_model() {
        let err = simple_chat("no-such-model", vec![], ChatOptions::default())
            .await
            .unwrap_err();
        assert!(err.to_string().contains("no-such-model"), "{err:?}");
    }

    #[test]
    fn register_provider_rejects_unknown() {
        let err = register_provider("NOPE", ProviderConfig::default()).unwrap_err();
        assert!(err.to_string().contains("未知供应商"), "{err:?}");
    }

    #[test]
    fn register_provider_and_list() {
        let cfg = ProviderConfig {
            api_key: Some("test-key".into()),
            base_url: Some("http://127.0.0.1:1".into()),
            default_model: Some("deepseek-chat".into()),
            default_effort: None,
        };
        register_provider("DEEPSEEK", cfg).unwrap();
        let list = list_providers();
        assert!(
            list.iter().any(|p| p.name == "DEEPSEEK"
                && p.models.contains(&"deepseek-chat".to_string())),
            "{list:?}"
        );
    }

    #[tokio::test]
    #[ignore = "需要真实 key 和网络"]
    async fn simple_chat_with_root_env_hits_real_api() {
        let resp = simple_chat(
            "deepseek-v4-flash",
            vec![Message::user("用一句话介绍你自己")],
            ChatOptions::default(),
        )
        .await
        .expect("simple_chat 全链路失败");
        assert!(!resp.text().is_empty());
        eprintln!("回复: {}", resp.text());
    }
}
