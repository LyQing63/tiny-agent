use anyhow::Context;
use serde::{Deserialize, Serialize};

/// 结构化 chat 响应（OpenAI Responses API 形状）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatResponse {
    pub id: String,
    pub object: String,
    pub created_at: u64,
    pub status: String,
    pub model: String,
    #[serde(default)]
    pub output: Vec<OutputItem>,
    #[serde(default)]
    pub usage: Option<Usage>,
}

impl ChatResponse {
    /// 简单构造（测试/退化场景用）
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            id: String::new(),
            object: "response".into(),
            created_at: 0,
            status: "completed".into(),
            model: String::new(),
            output: vec![OutputItem::message(text.into())],
            usage: None,
        }
    }

    /// 拼接所有输出文本
    pub fn text(&self) -> String {
        self.output.iter().filter_map(OutputItem::text).collect()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OutputItem {
    pub r#type: String, // "message" | "function_call"
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub role: String,
    #[serde(default)]
    pub content: Vec<ContentPart>,
    #[serde(default)]
    pub call_id: Option<String>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub arguments: Option<String>,
    #[serde(default)]
    pub action: Option<serde_json::Value>,
}

impl OutputItem {
    pub fn message(text: String) -> Self {
        Self {
            r#type: "message".into(),
            id: String::new(),
            status: "completed".into(),
            role: "assistant".into(),
            content: vec![ContentPart { r#type: "output_text".into(), text }],
            call_id: None,
            name: None,
            arguments: None,
            action: None,
        }
    }

    pub fn text(&self) -> Option<&str> {
        self.content
            .iter()
            .find_map(|c| (c.r#type == "output_text").then_some(c.text.as_str()))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ContentPart {
    pub r#type: String, // "output_text"
    pub text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Usage {
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub total_tokens: u64,
    #[serde(default)]
    pub cached_tokens: Option<u64>,
    #[serde(default)]
    pub reasoning_tokens: Option<u64>,
}

/// 流式事件
#[derive(Debug)]
pub enum ChatStreamEvent {
    /// 增量文本
    Text(String),
    /// 最终完整结构化响应（含 usage）
    Response(ChatResponse),
}

// ---------- OpenAI 兼容 chat/completions wire 响应 ----------

#[derive(Deserialize)]
pub struct ChatCompletionResponse {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub created: Option<u64>,
    pub choices: Vec<ChatCompletionChoice>,
    #[serde(default)]
    pub usage: Option<ChatCompletionUsage>,
}

#[derive(Deserialize)]
pub struct ChatCompletionChoice {
    pub message: ChatCompletionMessage,
    #[serde(default)]
    pub finish_reason: Option<String>,
}

#[derive(Deserialize)]
pub struct ChatCompletionMessage {
    #[serde(default)]
    pub role: Option<String>,
    #[serde(default)]
    pub content: Option<String>,
}

#[derive(Deserialize)]
pub struct ChatCompletionUsage {
    pub prompt_tokens: u64,
    pub completion_tokens: u64,
    pub total_tokens: u64,
}

impl ChatCompletionResponse {
    /// 取第一条 choice，转为结构化 ChatResponse
    pub fn into_response(self) -> anyhow::Result<ChatResponse> {
        let content = self
            .choices
            .into_iter()
            .next()
            .context("供应商返回空 choices")?
            .message
            .content
            .unwrap_or_default();
        let usage = self.usage.map(|u| Usage {
            input_tokens: u.prompt_tokens,
            output_tokens: u.completion_tokens,
            total_tokens: u.total_tokens,
            cached_tokens: None,
            reasoning_tokens: None,
        });
        Ok(ChatResponse {
            id: self.id,
            object: "response".into(),
            created_at: self.created.unwrap_or(0),
            status: "completed".into(),
            model: self.model,
            output: vec![OutputItem::message(content)],
            usage,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chat_completion_into_response() {
        let resp = ChatCompletionResponse {
            id: "id-1".into(),
            model: "deepseek-chat".into(),
            created: Some(123),
            choices: vec![ChatCompletionChoice {
                message: ChatCompletionMessage {
                    role: Some("assistant".into()),
                    content: Some("你好".into()),
                },
                finish_reason: Some("stop".into()),
            }],
            usage: Some(ChatCompletionUsage {
                prompt_tokens: 10,
                completion_tokens: 5,
                total_tokens: 15,
            }),
        };
        let r = resp.into_response().unwrap();
        assert_eq!(r.text(), "你好");
        assert_eq!(r.id, "id-1");
        assert_eq!(r.created_at, 123);
        assert_eq!(r.usage.unwrap().total_tokens, 15);
    }

    #[test]
    fn chat_completion_empty_choices_is_err() {
        let resp = ChatCompletionResponse {
            id: "".into(),
            model: "".into(),
            created: None,
            choices: vec![],
            usage: None,
        };
        assert!(resp.into_response().is_err());
    }
}
