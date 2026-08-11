use std::sync::LazyLock;
use std::time::Duration;

use anyhow::Context;
use serde::de::DeserializeOwned;
use serde::Serialize;

static CLIENT: LazyLock<reqwest::Client> = LazyLock::new(|| {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(60))
        .build()
        .expect("构建 HTTP client 失败")
});

/// 发送带 Bearer 认证的 JSON POST 请求，解析 JSON 响应。
pub async fn post_json<B, R>(url: &str, api_key: &str, body: &B) -> anyhow::Result<R>
where
    B: Serialize,
    R: DeserializeOwned,
{
    CLIENT
        .post(url)
        .bearer_auth(api_key)
        .json(body)
        .send()
        .await
        .context("HTTP 请求失败")?
        .error_for_status()
        .context("供应商返回非 2xx 状态码")?
        .json::<R>()
        .await
        .context("响应 JSON 解析失败")
}
