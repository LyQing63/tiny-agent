use std::env;
use dotenvy::dotenv;

#[derive(Default)]
pub struct ProviderConfig {
    pub api_key: Option<String>,
    pub base_url: Option<String>,
    pub default_model: Option<String>,
    pub default_effort: Option<String>,
}

// 构建获取 ProviderConfig 各个信息的key
fn build_with_prefix(provider: &str, key: &str) -> String {
    format!("{}_{}", provider, key)
}

// 从 env 中获取配置（不触发 dotenv，调用方负责在启动时加载一次）
fn load_env(key: &str) -> Option<String> {
    env::var(key).ok()
}

// 获取供应商的配置（启动时调用一次）
pub fn get_provider_config(provider: &str) -> Option<ProviderConfig> {
    dotenv().ok();
    let mut provider_config = ProviderConfig::default();
    provider_config.api_key = load_env(&build_with_prefix(provider, "API_KEY"));
    provider_config.base_url = load_env(&build_with_prefix(provider, "BASE_URL"));
    provider_config.default_model = load_env(&build_with_prefix(provider, "DEFAULT_MODEL"));
    provider_config.default_effort = load_env(&build_with_prefix(provider, "DEFAULT_EFFORT"));
    Some(provider_config)
}
