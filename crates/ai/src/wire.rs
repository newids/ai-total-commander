//! The formats of the providers: what a request looks like and how an answer arrives.
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::client::{Request, Usage};
use crate::{Address, Error};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Provider {
    #[default]
    Anthropic,
    OpenAi,
    /// Any server with the chat completions interface of OpenAI: Ollama, LM Studio and others.
    Compatible,
}

impl Provider {
    pub const ALL: [Self; 3] = [Self::Anthropic, Self::OpenAi, Self::Compatible];

    /// For [`Provider::Compatible`] only a suggestion.
    pub fn default_address(self) -> &'static str {
        match self {
            Self::Anthropic => "https://api.anthropic.com",
            Self::OpenAi => "https://api.openai.com/v1",
            Self::Compatible => "http://localhost:11434/v1",
        }
    }
}

/// A model at a provider.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Service {
    pub provider: Provider,
    pub address: Address,
    pub model: String,
}

impl Service {
    pub(crate) fn needs_key(&self) -> bool {
        self.provider != Provider::Compatible
    }

    pub(crate) fn headers(&self, key: Option<&str>) -> Vec<(&'static str, String)> {
        let mut headers = Vec::new();
        if self.provider == Provider::Anthropic {
            headers.push(("anthropic-version", "2026-10-21".to_string()));
            headers.extend(key.map(|key| ("x-api-key", key.to_string())));
        } else {
            headers.extend(key.map(|key| ("authorization", format!("Bearer {key}"))));
        }
        headers
    }

    pub(crate) fn models_url(&self) -> String {
        self.address.join(match self.provider {
            Provider::Anthropic => "/v1/models?limit=1000",
            _ => "/models",
        })
    }

    pub(crate) fn send_url(&self) -> String {
        self.address.join(match self.provider {
            Provider::Anthropic => "/v1/messages",
            _ => "/chat/completions",
        })
    }

    /// The request as it goes over the wire.
    pub fn body(&self, r: &Request) -> Value {
        if self.provider == Provider::Anthropic {
            let mut body = json!({
                "model": self.model,
                "max_tokens": r.max_tokens,
                "stream": true,
                "system": r.system,
                "messages": [{ "role": "user", "content": r.content }],
            });
            if let Some((_, schema)) = &r.schema {
                body["output_config"] =
                    json!({ "format": { "type": "json_schema", "schema": schema } });
            }
            return body;
        }
        let mut body = json!({
            "model": self.model,
            "stream": true,
            "stream_options": { "include_usage": true },
            "messages": [
                { "role": "system", "content": r.system },
                { "role": "user", "content": r.content },
            ],
        });
        let limit = if self.provider == Provider::OpenAi {
            "max_completion_tokens"
        } else {
            "max_tokens"
        };
        body[limit] = r.max_tokens.into();
        if let Some((name, schema)) = &r.schema {
            body["response_format"] = json!({
                "type": "json_schema",
                "json_schema": { "name": name, "strict": true, "schema": schema },
            });
        }
        body
    }
}

/// Puts an answer together from the events of a stream.
#[derive(Default)]
pub(crate) struct Collected {
    /// One per text block; the last one holds the result of a structured request.
    pub blocks: Vec<String>,
    /// Text and reasoning received, to show that something is happening.
    pub received: usize,
    pub usage: Usage,
    stop: Option<String>,
    declined: bool,
    pub done: bool,
}

impl Collected {
    /// `data` of one server-sent event.
    pub fn event(&mut self, provider: Provider, data: &str) -> Result<(), Error> {
        if data == "[DONE]" {
            self.done = true;
            return Ok(());
        }
        let event: Value =
            serde_json::from_str(data).map_err(|e| Error::BadReply(e.to_string()))?;
        if let Some(error) = event.get("error").filter(|e| !e.is_null()) {
            return Err(stream_error(error));
        }
        if provider == Provider::Anthropic {
            self.anthropic(&event);
        } else {
            self.openai(&event);
        }
        Ok(())
    }

    fn anthropic(&mut self, event: &Value) {
        match event["type"].as_str().unwrap_or_default() {
            "message_start" => {
                let usage = &event["message"]["usage"];
                let parts = [
                    "input_tokens",
                    "cache_read_input_tokens",
                    "cache_creation_input_tokens",
                ];
                self.usage.input = parts.iter().filter_map(|p| usage[*p].as_u64()).sum();
            }
            "content_block_start" if event["content_block"]["type"] == "text" => {
                let text = event["content_block"]["text"].as_str().unwrap_or_default();
                self.blocks.push(text.to_string());
            }
            "content_block_delta" => {
                let delta = &event["delta"];
                if let Some(text) = delta["text"].as_str() {
                    self.text(text);
                } else if let Some(text) = delta["thinking"].as_str() {
                    self.received += text.chars().count();
                }
            }
            "message_delta" => {
                if let Some(stop) = event["delta"]["stop_reason"].as_str() {
                    self.stop = Some(stop.to_string());
                }
                if let Some(n) = event["usage"]["output_tokens"].as_u64() {
                    self.usage.output = n;
                }
            }
            "message_stop" => self.done = true,
            _ => {}
        }
    }

    fn openai(&mut self, event: &Value) {
        if let Some(n) = event["usage"]["prompt_tokens"].as_u64() {
            self.usage.input = n;
        }
        if let Some(n) = event["usage"]["completion_tokens"].as_u64() {
            self.usage.output = n;
        }
        let choice = &event["choices"][0];
        let delta = &choice["delta"];
        if let Some(text) = delta["content"].as_str().filter(|t| !t.is_empty()) {
            if self.blocks.is_empty() {
                self.blocks.push(String::new());
            }
            self.text(text);
        }
        for name in ["reasoning", "reasoning_content"] {
            self.received += delta[name].as_str().map_or(0, |t| t.chars().count());
        }
        self.declined |= delta["refusal"].as_str().is_some_and(|t| !t.is_empty());
        if let Some(stop) = choice["finish_reason"].as_str() {
            self.stop = Some(stop.to_string());
        }
    }

    fn text(&mut self, text: &str) {
        self.received += text.chars().count();
        if let Some(block) = self.blocks.last_mut() {
            block.push_str(text);
        }
    }

    /// Whether the answer is complete and usable.
    pub fn check(&self) -> Result<(), Error> {
        if self.declined {
            return Err(Error::Declined);
        }
        match self.stop.as_deref() {
            Some("end_turn" | "stop_sequence" | "stop") => Ok(()),
            Some("max_tokens" | "model_context_window_exceeded" | "length") => Err(Error::Cut),
            Some("refusal" | "content_filter") => Err(Error::Declined),
            Some(other) => Err(Error::BadReply(other.to_string())),
            None => Err(Error::Network("the connection ended early".into())),
        }
    }
}

fn stream_error(error: &Value) -> Error {
    match error["type"].as_str().unwrap_or_default() {
        "overloaded_error" => Error::Unavailable(529),
        "api_error" | "server_error" => Error::Unavailable(500),
        "rate_limit_error" => Error::RateLimited,
        "timeout_error" => Error::Timeout,
        _ => Error::Rejected(200, error_text(error)),
    }
}

/// For an answer with an HTTP error status.
pub(crate) fn status_error(status: u16, body: &str) -> Error {
    let body: Value = serde_json::from_str(body).unwrap_or_default();
    // Ollama sends the message as the error itself.
    let error = &body["error"];
    let text = error_text(error);
    let code = error["code"].as_str().unwrap_or_default();
    match status {
        401 => Error::Key,
        402 => Error::Billing(text),
        429 if code == "insufficient_quota" => Error::Billing(text),
        403 => Error::Forbidden(text),
        404 => Error::NotFound(text),
        413 => Error::TooLarge,
        429 => Error::RateLimited,
        500.. => Error::Unavailable(status),
        _ => Error::Rejected(status, text),
    }
}

/// Text of a server, made fit to be shown: one short line.
fn error_text(error: &Value) -> String {
    let text = error["message"]
        .as_str()
        .or(error.as_str())
        .unwrap_or_default();
    let line: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    line.trim().chars().take(300).collect()
}
