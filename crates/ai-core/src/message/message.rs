use serde::Serialize;

use super::ChatOptions;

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

/// OpenAI 兼容 chat/completions 请求体（options 扁平化注入顶层）
#[derive(Serialize)]
pub struct ChatRequest<'a> {
    pub model: &'a str,
    pub messages: &'a [Message],
    #[serde(flatten)]
    pub options: ChatOptions,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_wire_format() {
        let req = ChatRequest {
            model: "deepseek-chat",
            messages: &[Message::system("be brief"), Message::user("hi")],
            options: ChatOptions { max_tokens: Some(42), ..Default::default() },
        };
        let json = serde_json::to_value(&req).unwrap();
        assert_eq!(json["model"], "deepseek-chat");
        assert_eq!(json["messages"][0]["role"], "system");
        assert_eq!(json["messages"][1]["role"], "user");
        assert_eq!(json["messages"][1]["content"], "hi");
        // options 扁平化注入 + 默认值
        assert_eq!(json["max_tokens"], 42);
        assert_eq!(json["stream"], false);
        assert_eq!(json["temperature"], 1.0);
        assert!(json.get("thinking").is_none(), "None 字段应被跳过: {json}");
    }
}
