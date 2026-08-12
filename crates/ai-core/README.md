# ai-core

AI 请求层：供应商适配、配置加载、HTTP 传输。对外只暴露一个门面方法 `simple_chat`，按 model 自动路由到对应供应商。

## 分层架构

```
调用方（ai-agent / 外部）
        │  simple_chat(model, messages)
        ▼
lib.rs  Facade ── 注册表懒构建（OnceLock，首次调用时从 env 构建一次）
        │
        ▼
provider  ProviderRegistry  model → Arc<dyn Provider>（注册表模式）
        │
        ▼
provider  DeepSeek（适配层：URL / 默认值 / 校验）
        │
        ▼
api      post_json（传输：Bearer 认证 + JSON 进出，共享连接池，60s 超时）
```

职责边界：**api = 传输（怎么发），message = 格式（发什么），provider = 适配（URL/默认值），registry = 路由（model → provider）**。

## 各模块

| 模块 | 职责 |
|------|------|
| `api` | 通用 HTTP 传输：`post_json<B, R>(url, api_key, body)` |
| `config` | `ProviderConfig` + `get_provider_config(name)`：启动时从 env 读取 |
| `message` | 域模型：`Message`（构造器 user/assistant/system）、`ChatRequest`/`ChatResponse`（OpenAI 兼容 wire 格式）、`Response` |
| `provider` | `Provider` trait（含 `models()`）、`PROVIDERS` 清单（`[env 前缀, 构造器]`）、`ProviderRegistry`、供应商适配 |

## 数据流（simple_chat）

1. 首次调用：`build_registry` 遍历 `PROVIDERS` 清单，对每个已配置（env 有非空 key）的供应商构建实例
2. 每个实例注册在其 `models` 列表 + 配置的 `default_model` 下
3. `simple_chat(model)` → 注册表定位 → `provider.chat(messages)` → `post_json` → 真实请求
4. 之后调用直接命中已构建的注册表，零配置开销

## env 约定

```
DEEPSEEK_API=sk-xxx              # <NAME>_API
DEEPSEEK_BASE_URL=https://api.deepseek.com
DEEPSEEK_DEFAULT_MODEL=deepseek-chat
DEEPSEEK_DEFAULT_EFFORT=          # 预留
```

## 接入新供应商

1. `provider/openai.rs` 实现 `Provider`（调 `post_json` + `ChatRequest`/`ChatResponse`）
2. 定义 `MODELS` 常量
3. `PROVIDERS` 清单加一行（name = env 前缀）

config、registry、facade 零改动。

## 测试

```bash
cargo test -p ai-core                # hermetic：mock 服务器 + 单元测试
cargo test -p ai-core -- --ignored   # 真实集成：读根目录 .env，请求真实 API
```

## 已知隐患 / 设计权衡

1. **model 路由 ≠ 实际请求 model**：注册表按 model 定位 provider，但 `chat()` 使用 provider 配置里的 `default_model` 发起请求。`simple_chat("deepseek-reasoner", ...)` 会路由到 DeepSeek，但请求体里可能仍是 `deepseek-v4-flash`。若需"传入 model 即请求 model"，`Provider::chat` 需加 model 参数。
2. **注册表一旦构建不再刷新**：运行期改 env 不生效（重启生效，符合"启动时读取"设计，需知晓）。
3. **env 缺失静默降级**：key 缺失时供应商直接不注册，报错发生在运行时（"未注册的 model"），而非启动时。启动时校验需调用方主动检查。
4. **Response 只保留文本**：usage、finish_reason、reasoning_content（deepseek-reasoner）均被丢弃，将来做流式/统计需扩展 wire 结构。
5. **无重试**：手写 reqwest 相比 async-openai 无自动重试/退避，网络抖动直接报错。
6. **全局 60s 超时**：所有请求共享，无 per-call 配置。
7. **测试与静态 REGISTRY 耦合**：OnceLock 全局状态使 facade 无法注入 mock，真实路由测试依赖真实 API。
8. **`default_effort` 字段未使用**：预留字段。
9. **key 安全**：`.env` 不入库（已 gitignore + `.example.env`），曾误提交过，历史已清理；key 视为敏感信息。
