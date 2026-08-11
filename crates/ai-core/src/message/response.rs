#[derive(Debug)]
pub struct Response {
    content: String,
}

impl Response {
    pub fn new(content: impl Into<String>) -> Self {
        Self { content: content.into() }
    }

    pub fn text(&self) -> &str {
        &self.content
    }
}
