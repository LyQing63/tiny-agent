use anyhow::Context;
use serde::{Deserialize, Serialize};

use super::Response;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "lowercase")]
enum Role {
    User,
    Assistant,
    System,
}

#[derive(Debug, Clone, Serialize)]
pub struct Message {
    role: Role,
    content: String,
}

impl Message {
    pub fn user(content: impl Into<String>) -> Self {
        Self { role: Role::User, content: content.into() }
    }

    pub fn assistant(content: impl Into<String>) -> Self {
        Self { role: Role::Assistant, content: content.into() }
    }

    pub fn system(content: impl Into<String>) -> Self {
        Self { role: Role::System, content: content.into() }
    }
}

/// OpenAI 兼容 chat/completions 请求体
#[derive(Serialize)]
pub struct ChatRequest<'a> {
    pub model: &'a str,
    pub messages: &'a [Message],
}

/// OpenAI 兼容 chat/completions 响应体
#[derive(Deserialize)]
pub struct ChatResponse {
    choices: Vec<Choice>,
}

#[derive(Deserialize)]
struct Choice {
    message: ResponseMessage,
}

#[derive(Deserialize)]
struct ResponseMessage {
    content: String,
}

impl ChatResponse {
    /// 取第一条 choice 的文本，转为共享的 Response
    pub fn into_response(self) -> anyhow::Result<Response> {
        let content = self
            .choices
            .into_iter()
            .next()
            .context("供应商返回空 choices")?
            .message
            .content;
        Ok(Response::new(content))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_wire_format() {
        let req = ChatRequest {
            model: "deepseek-chat",
            messages: &[Message::system("be brief"), Message::user("hi")],
        };
        let json = serde_json::to_value(&req).unwrap();
        assert_eq!(json["model"], "deepseek-chat");
        assert_eq!(json["messages"][0]["role"], "system");
        assert_eq!(json["messages"][1]["role"], "user");
        assert_eq!(json["messages"][1]["content"], "hi");
    }

    #[test]
    fn chat_response_into_response() {
        let resp = ChatResponse {
            choices: vec![Choice { message: ResponseMessage { content: "你好".into() } }],
        };
        assert_eq!(resp.into_response().unwrap().text(), "你好");
    }

    #[test]
    fn chat_response_empty_choices_is_err() {
        let resp = ChatResponse { choices: vec![] };
        assert!(resp.into_response().is_err());
    }
}
