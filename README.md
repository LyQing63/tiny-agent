# tiny_agent

一个轻量的 AI Agent 脚手架：多供应商模型调用 + agent 管理层，结构精简，适合作为大型项目的起点。

## 架构

Cargo workspace，两个 crate：

| crate | 职责 |
|-------|------|
| `ai-core` | AI 请求层：门面 `simple_chat`/`simple_chat_stream`/`register_provider`/`list_providers`、供应商适配（Registry 路由）、配置加载、HTTP 传输 |
| `ai-agent` | Agent 管理层：会话编排、工具调用、任务循环（骨架，待实现） |

```
agent (ai-agent) ──调用──▶ Provider trait (ai-core)
                             ├── DeepSeek（已实现）
                             ├── OpenAI / Anthropic（按需接入）
                             └── 配置从 env 启动时加载一次
```

## 模块划分（ai-core）

- `api/` —— 通用 HTTP 传输：`post_json`（Bearer 认证 + JSON 进出，60s 超时，共享连接池）
- `config/` —— 供应商配置：启动时从 `.env` 读取一次，`get_provider_config("DEEPSEEK")` 返回 `ProviderConfig`
- `message/` —— chat 域模型：`Message`、`ChatRequest`/`ChatResponse`（OpenAI 兼容 wire 格式）、`Response`
- `provider/` —— `Provider` trait + 各供应商适配；配置由上层注入，provider 不感知配置来源

职责边界：**api = 传输（怎么发），message = 格式（发什么），provider = 供应商适配（URL/默认值）**。

## 快速开始

根目录 `.env`：

```
DEEPSEEK_API_KEY=sk-xxx
DEEPSEEK_BASE_URL=https://api.deepseek.com
DEEPSEEK_DEFAULT_MODEL=deepseek-chat
```

约定：`<PROVIDER>_API`、`<PROVIDER>_BASE_URL`、`<PROVIDER>_DEFAULT_MODEL`。

```rust
use ai_core::{message::Message, simple_chat, ChatOptions};

let context = vec![Message::user("你好")];
let resp = simple_chat("deepseek-chat", context, ChatOptions::default()).await?;
println!("{}", resp.text());
```

## 测试

```bash
cargo test -p ai-core                # 单元 + mock 测试（不碰网络和真实 key）
cargo test -p ai-core -- --ignored   # 真实集成测试（读根目录 .env，请求真实 API）
```

## 新增供应商

OpenAI 兼容供应商只需三步：在 `provider/` 下新建文件，实现 `Provider::chat`（调 `post_json` + `ChatRequest`/`ChatResponse`），在 `provider/mod.rs` 导出。

## 后续方向

- `ai-agent`：会话管理、工具调用、多轮任务循环
- 配置源迁移：`get_provider_config` 目前读 env，后续可切换到沙箱配置，接口不变
- 流式响应（SSE）
