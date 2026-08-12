# ai-core

AI 请求层：供应商适配、配置加载、HTTP 传输、流式。对外门面只暴露四个方法，按 model 自动路由到对应供应商。

## 门面 API

```rust
// 完整对话：model 路由 + 上下文 + 模型配置项
let resp = simple_chat("deepseek-chat", context, options).await?;
resp.text(); // 拼接输出文本

// 流式对话：返回事件通道，Text 增量 + Response 收尾（含 usage）
let mut rx = simple_chat_stream("deepseek-chat", context, options).await?;
while let Some(ev) = rx.recv().await {
    match ev? {
        ChatStreamEvent::Text(t) => print!("{t}"),
        ChatStreamEvent::Response(r) => { /* 完整结构化响应 */ }
    }
}

// 动态注册供应商（name 需已在 PROVIDERS 中登记）
register_provider("DEEPSEEK", config)?;

// 可用供应商清单：名称 + 可路由 models
let providers = list_providers();
```

需在 tokio runtime 内调用。注册表首次调用时从 env 懒构建，之后可动态增补。

## 分层架构

```
调用方（ai-agent / 外部）
        │  simple_chat / simple_chat_stream / register_provider / list_providers
        ▼
lib.rs  Facade ── 注册表（OnceLock<RwLock<ProviderRegistry>>）
        │
        ▼
provider  ProviderRegistry  model → Arc<dyn Provider>（注册表模式）
        │
        ▼
provider  DeepSeek（适配层：URL / 默认值 / wire ↔ 域模型映射）
        │
        ▼
api      post_json / post_stream（传输：Bearer + JSON + SSE 解析）
```

职责边界：**api = 传输（怎么发），message = 格式（发什么），provider = 适配（映射），registry = 路由（model → provider）**。

## 各模块

| 模块 | 职责 |
|------|------|
| `api` | `post_json` / `post_stream`：统一请求器带指数退避重试（最多 5 次），SSE 流解析（独立无超时 client） |
| `config` | `ProviderConfig` + `get_provider_config(name)`：启动时从 env 读取 |
| `message` | `Message`、`ChatOptions`（模型配置项）、`ChatRequest`（wire）、`ChatResponse`（结构化响应）、`ChatStreamEvent` |
| `provider` | `Provider` trait（含默认流式退化实现）、`PROVIDERS` 清单（`[env 前缀, 构造器]`）、`ProviderRegistry` |

## 结构化响应（ChatResponse）

OpenAI Responses API 形状：`id` / `object` / `created_at` / `status` / `model` / `output[]`（message 或 function_call，含 content 文本）/ `usage`（input/output/total tokens）。`ChatCompletionResponse`（wire）经 `into_response()` 映射。

## 模型配置项（ChatOptions）

thinking / reasoning_effort / max_tokens / response_format / stop / stream / temperature / top_p / tools / tool_choice / logprobs / top_logprobs。`None` 字段序列化时跳过，经 `#[serde(flatten)]` 注入 wire 请求顶层。

## env 约定

```
DEEPSEEK_API=sk-xxx              # <NAME>_API
DEEPSEEK_BASE_URL=https://api.deepseek.com
DEEPSEEK_DEFAULT_MODEL=deepseek-chat
DEEPSEEK_DEFAULT_EFFORT=          # 预留
```

## 接入新供应商

1. `provider/openai.rs` 实现 `Provider`（chat + chat_stream，可只实现 chat 用默认流式）
2. 定义 `MODELS` 常量
3. `PROVIDERS` 清单加一行（name = env 前缀）

config、registry、facade 零改动。

## 测试

```bash
cargo test -p ai-core                # hermetic：mock 服务器 + SSE mock + 单元测试
cargo test -p ai-core -- --ignored   # 真实集成：读根目录 .env，真实 API（含流式）
```

## 已知隐患 / 设计权衡

1. **model 记忆语义**：请求的 model 直接进入请求体（路由 model = 请求 model）。provider 会记住用户习惯：请求 model / reasoning_effort 与配置不一致时更新 `default_model` / `default_effort`（进程内生效，不写回 .env）。
2. **thinking 参数为 Responses API 字段**：deepseek 走 chat/completions，传 `thinking` 可能被拒（未知参数），仅在显式设置时发送。
3. **注册表构建后不刷新 env**：运行期改 .env 不生效（重启生效）；env 缺失时供应商静默不注册，报错发生在运行时。
4. **流式无超时**：SSE 可能持续超过 60s，终止由调用方控制（关闭 receiver）。
5. **重试策略**：传输错误 / 429 / 5xx 指数退避重试最多 5 次（500ms × 2^n，上限 8s，Retry-After 优先）；4xx 不重试。流式重试仅覆盖发送阶段，数据流动后中途错误不重试。
6. **全局注册表是测试间共享状态**：`register_provider` 的测试会污染后续测试的注册表内容。
7. **`default_effort` 字段未使用**：仅被记忆逻辑写入，请求体不发送。
8. **key 安全**：`.env` 不入库（已 gitignore + `.example.env`），key 视为敏感信息。
