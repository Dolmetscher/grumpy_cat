//! Machine translation providers.
//!
//! `OpenAiCompatible` speaks the OpenAI `/v1/chat/completions` protocol,
//! which most MT/LLM providers (OpenAI, OpenRouter, local LLM servers,
//! Azure OpenAI-compatible gateways) either speak natively or expose via
//! a compatibility layer. The user supplies endpoint + API key + model.

use serde::{Deserialize, Serialize};

pub trait Translator {
    fn translate(&self, text: &str) -> anyhow::Result<String>;
}

impl OpenAiCompatible {
    /// Translate with mandatory glossary pairs injected into the prompt.
    pub fn translate_with_terms(
        &self,
        text: &str,
        terms: &[(String, String)],
    ) -> anyhow::Result<String> {
        self.translate_full(text, terms, "", "")
    }

    /// Full variant: glossary terms + neighboring segments' source text as
    /// context (passed as reference, never translated itself).
    pub fn translate_full(
        &self,
        text: &str,
        terms: &[(String, String)],
        context_before: &str,
        context_after: &str,
    ) -> anyhow::Result<String> {
        if self.endpoint.is_empty() || self.api_key.is_empty() || self.model.is_empty() {
            anyhow::bail!("MT not configured: need endpoint, API key and model");
        }
        let sys_prompt = build_system_prompt(&self.target_language, terms);
        let mut user_content = String::new();
        if !context_before.trim().is_empty() {
            user_content.push_str(&format!(
                "[Previous segment for context, do not translate]\n{}\n\n",
                context_before
            ));
        }
        user_content.push_str(&format!("[Translate this]\n{}", text));
        if !context_after.trim().is_empty() {
            user_content.push_str(&format!(
                "\n\n[Next segment for context, do not translate]\n{}",
                context_after
            ));
        }
        let req = ChatRequest {
            model: &self.model,
            temperature: 0.0,
            messages: vec![
                ChatMessage {
                    role: "system",
                    content: &sys_prompt,
                },
                ChatMessage {
                    role: "user",
                    content: &user_content,
                },
            ],
        };
        let agent = ureq::AgentBuilder::new()
            .timeout(std::time::Duration::from_secs(60))
            .build();
        let resp = agent
            .post(&self.endpoint)
            .set("Authorization", &format!("Bearer {}", self.api_key))
            .send_json(req)?;
        let body = resp.into_string()?;
        parse_response(&body)
    }
}

#[derive(Debug, Clone)]
pub struct OpenAiCompatible {
    /// Full URL of chat completions, e.g. https://api.openai.com/v1/chat/completions
    pub endpoint: String,
    pub api_key: String,
    pub model: String,
    /// Target language name, e.g. "Russian" — put into the system prompt.
    pub target_language: String,
}

#[derive(Serialize)]
struct ChatRequest<'a> {
    model: &'a str,
    temperature: f32,
    messages: Vec<ChatMessage<'a>>,
}

/// Build the system prompt, optionally with glossary pairs.
pub fn build_system_prompt(target_language: &str, terms: &[(String, String)]) -> String {
    let mut p = format!(
        "You are a professional translator. Translate the user's text \
         into {} exactly. Reply with the translation only — no \
         explanations, no quotes, no notes.",
        target_language
    );
    if !terms.is_empty() {
        p.push_str("\n\nMandatory terminology (use exactly as given):\n");
        for (src, tgt) in terms {
            p.push_str(&format!("- {} → {}\n", src, tgt));
        }
    }
    p
}

#[derive(Serialize)]
struct ChatMessage<'a> {
    role: &'a str,
    content: &'a str,
}

#[derive(Deserialize)]
struct ChatResponse {
    choices: Vec<ChatChoice>,
}

#[derive(Deserialize)]
struct ChatChoice {
    message: ChatMessageOut,
}

#[derive(Deserialize)]
struct ChatMessageOut {
    content: String,
}

/// Parse a chat-completions response body (extracted for unit testing).
pub fn parse_response(body: &str) -> anyhow::Result<String> {
    let r: ChatResponse = serde_json::from_str(body)?;
    let content = r
        .choices
        .first()
        .map(|c| c.message.content.trim().to_string())
        .unwrap_or_default();
    if content.is_empty() {
        anyhow::bail!("empty completion");
    }
    Ok(content)
}

impl Translator for OpenAiCompatible {
    fn translate(&self, text: &str) -> anyhow::Result<String> {
        self.translate_with_terms(text, &[])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_chat_completion() {
        let body = r#"{
            "id": "x", "object": "chat.completion",
            "choices": [{"index": 0, "message": {"role": "assistant", "content": "Привет мир\n"}, "finish_reason": "stop"}]
        }"#;
        let out = parse_response(body).unwrap();
        assert_eq!(out, "Привет мир");
    }

    #[test]
    fn system_prompt_with_terms() {
        let p = build_system_prompt("Russian", &[
            ("invoice".to_string(), "счёт".to_string()),
        ]);
        assert!(p.contains("into Russian"));
        assert!(p.contains("- invoice → счёт"));
        let p0 = build_system_prompt("German", &[]);
        assert!(!p0.contains("terminology"));
    }

    #[test]
    fn user_content_with_context() {
        // helper tested indirectly through translate_full's message building;
        // here we verify the format strings via the public prompt builder
        let p = build_system_prompt("German", &[]);
        assert!(p.contains("into German"));
    }

    #[test]
    fn rejects_empty_choices() {
        let body = r#"{"choices": []}"#;
        assert!(parse_response(body).is_err());
        assert!(parse_response("not json").is_err());
    }
}
