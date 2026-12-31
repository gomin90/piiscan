//! External second-pass review adapters. No GGUF/ONNX runtime is implemented.
//! Jev uses TypeSafe's native System One Choice API; BYO and Alibaba use an
//! OpenAI-compatible chat-completions endpoint; Anthropic uses Messages API.
use std::collections::BTreeMap;
use std::time::Duration;

use anyhow::{bail, Result};
use reqwest::{Client, Url};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::prompt::{build_prompt, confidence_for, parse_answer, JudgeAnswer, JudgeRequest};
use super::{JudgeItem, JudgeOutcome};
use crate::config::{LlmBackend, Settings};
use crate::rules::PiiType;

#[derive(Clone, Copy)]
enum AuthScheme {
    Bearer,
    Anthropic,
}

#[derive(Clone)]
pub struct ExternalLlmClient {
    backend: LlmBackend,
    endpoint: String,
    model: String,
    api_key: Option<String>,
    auth: AuthScheme,
    api_version: Option<String>,
    client: Client,
}

fn env_nonempty(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

fn parse_http_url(base_url: &str) -> Result<Url> {
    let url =
        Url::parse(base_url).map_err(|e| anyhow::anyhow!("invalid external API base URL: {e}"))?;
    if url.scheme() != "http" && url.scheme() != "https" {
        bail!("external API URL must use http or https");
    }
    if url.host_str().is_none() || !url.username().is_empty() || url.password().is_some() {
        bail!("external API URL must be valid and must not contain embedded credentials");
    }
    if url.query().is_some() || url.fragment().is_some() {
        bail!("external API URL must not contain a query or fragment");
    }
    Ok(url)
}

fn completions_url(base_url: &str) -> Result<String> {
    let mut url = parse_http_url(base_url)?;
    let path = url.path().trim_end_matches('/').to_string();
    let path = if path.ends_with("/v1/chat/completions") {
        path
    } else if path.ends_with("/v1") {
        format!("{path}/chat/completions")
    } else {
        format!("{path}/v1/chat/completions")
    };
    url.set_path(&path);
    Ok(url.to_string())
}

fn systemone_url(base_url: &str) -> Result<String> {
    let mut url = parse_http_url(base_url)?;
    let path = url.path().trim_end_matches('/').to_string();
    let path = if path.ends_with("/v1/systemone") {
        path
    } else if path.ends_with("/v1") {
        format!("{path}/systemone")
    } else {
        format!("{path}/v1/systemone")
    };
    url.set_path(&path);
    Ok(url.to_string())
}

fn messages_url(base_url: &str) -> Result<String> {
    let mut url = parse_http_url(base_url)?;
    let path = url.path().trim_end_matches('/').to_string();
    let path = if path.ends_with("/v1/messages") {
        path
    } else if path.ends_with("/v1") {
        format!("{path}/messages")
    } else {
        format!("{path}/v1/messages")
    };
    url.set_path(&path);
    Ok(url.to_string())
}

fn completion_content(value: &Value) -> Result<String> {
    value
        .pointer("/choices/0/message/content")
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| anyhow::anyhow!("LLM response has no choices[0].message.content string"))
}

fn anthropic_content(value: &Value) -> Result<String> {
    value
        .get("content")
        .and_then(Value::as_array)
        .and_then(|blocks| {
            blocks.iter().find_map(|block| {
                if block.get("type").and_then(Value::as_str) == Some("text") {
                    block.get("text").and_then(Value::as_str)
                } else {
                    None
                }
            })
        })
        .map(str::to_string)
        .ok_or_else(|| anyhow::anyhow!("Anthropic response has no text content block"))
}

#[derive(Debug, Serialize)]
struct ChoiceQuestion {
    #[serde(rename = "type")]
    kind: &'static str,
    instructions: String,
    criteria: BTreeMap<String, String>,
}

#[derive(Debug, Serialize)]
struct SystemOneRequest<'a> {
    model: &'a str,
    state: Value,
    questions: BTreeMap<String, ChoiceQuestion>,
}

#[derive(Debug, Deserialize)]
struct SystemOneResponse {
    answers: BTreeMap<String, ChoiceAnswer>,
}

#[derive(Debug, Deserialize)]
struct ChoiceAnswer {
    #[serde(rename = "type")]
    kind: String,
    choice: String,
    confidence: f64,
    probabilities: BTreeMap<String, f64>,
}

/// Build one native TypeSafe System One request. The state contains only the
/// masked value and sanitized metadata; criteria map stable option names back
/// to the existing rule finding without ever sending the raw cell value.
fn jev_request<'a>(
    item: &JudgeItem,
    model: &'a str,
) -> (SystemOneRequest<'a>, BTreeMap<String, Option<PiiType>>) {
    let mut criteria = BTreeMap::new();
    let mut choices = BTreeMap::new();
    for (index, pii) in item.candidates.iter().take(24).enumerate() {
        let key = format!("option_{index}");
        criteria.insert(
            key.clone(),
            format!("{} ({})", pii.label_ko(), pii.label_en()),
        );
        choices.insert(key, Some(*pii));
    }
    criteria.insert(
        "none".to_string(),
        "None of the listed PII categories applies".to_string(),
    );
    choices.insert("none".to_string(), None);

    let question = ChoiceQuestion {
        kind: "choice",
        instructions: concat!(
            "Classify this masked database cell into one of the provided PII categories. ",
            "Use the column, context, and masked shape only. Choose none if no listed category applies."
        )
        .to_string(),
        criteria,
    };
    let request = SystemOneRequest {
        model,
        state: serde_json::json!({
            "column": item.column.clone(),
            "masked_value": item.masked_value.clone(),
            "context": item.context_note.clone(),
        }),
        questions: BTreeMap::from([("pii_classification".to_string(), question)]),
    };
    (request, choices)
}

fn parse_jev_outcome(
    item_id: u64,
    value: Value,
    choices: &BTreeMap<String, Option<PiiType>>,
) -> Result<JudgeOutcome> {
    let response: SystemOneResponse =
        serde_json::from_value(value).map_err(|e| anyhow::anyhow!("invalid Jev response: {e}"))?;
    let answer = response
        .answers
        .get("pii_classification")
        .ok_or_else(|| anyhow::anyhow!("Jev response has no pii_classification answer"))?;
    if answer.kind != "choice" {
        bail!("Jev returned type '{}' instead of 'choice'", answer.kind);
    }
    if !answer.confidence.is_finite() || !(0.0..=1.0).contains(&answer.confidence) {
        bail!("Jev returned confidence outside 0..=1");
    }
    if !answer.probabilities.contains_key(&answer.choice) {
        bail!("Jev response has no probability for selected choice");
    }
    let chosen = match choices.get(&answer.choice) {
        Some(choice) => *choice,
        None => bail!("Jev returned unknown choice '{}'", answer.choice),
    };
    Ok(JudgeOutcome {
        id: item_id,
        chosen,
        confidence: answer.confidence,
        raw: String::new(),
    })
}

impl ExternalLlmClient {
    /// Build the appropriate HTTP adapter from persisted settings and environment
    /// variables. API keys are never read from or written to settings.json.
    /// Jev uses TYPESAFE_* first, then PIISCAN_LLM_* as compatibility overrides;
    /// BYO uses PIISCAN_LLM_* exclusively. Anthropic and Alibaba use their
    /// provider-specific environment variables first.
    pub fn from_settings(settings: &Settings) -> Result<Option<Self>> {
        let backend = settings.llm_backend;
        if backend == LlmBackend::None {
            return Ok(None);
        }
        let client = Client::builder().timeout(Duration::from_secs(60)).build()?;

        match backend {
            LlmBackend::Jevai => {
                let configured_url = settings.llm_base_url.trim();
                let base_url = env_nonempty("TYPESAFE_BASE_URL")
                    .or_else(|| env_nonempty("PIISCAN_LLM_BASE_URL"))
                    .unwrap_or_else(|| {
                        if configured_url.is_empty() {
                            "https://api.typesafe.ai".to_string()
                        } else {
                            configured_url.to_string()
                        }
                    });
                let model = env_nonempty("TYPESAFE_DEFAULT_MODEL")
                    .or_else(|| env_nonempty("PIISCAN_LLM_MODEL"))
                    .unwrap_or_else(|| {
                        let configured = settings.llm_model.trim();
                        if configured.is_empty() {
                            "jev-latest".to_string()
                        } else {
                            configured.to_string()
                        }
                    });
                let Some(api_key) = env_nonempty("TYPESAFE_API_KEY")
                    .or_else(|| env_nonempty("PIISCAN_LLM_API_KEY"))
                else {
                    bail!("TypeSafe Jev requires TYPESAFE_API_KEY (or PIISCAN_LLM_API_KEY)");
                };
                let endpoint = systemone_url(&base_url)?;
                Ok(Some(Self {
                    backend,
                    endpoint,
                    model,
                    api_key: Some(api_key),
                    auth: AuthScheme::Bearer,
                    api_version: None,
                    client,
                }))
            }
            LlmBackend::Byo => {
                let base_url = env_nonempty("PIISCAN_LLM_BASE_URL")
                    .unwrap_or_else(|| settings.llm_base_url.trim().to_string());
                if base_url.is_empty() {
                    bail!(
                        "BYO LLM base URL is required (set llm_base_url or PIISCAN_LLM_BASE_URL)"
                    );
                }
                let model = env_nonempty("PIISCAN_LLM_MODEL")
                    .unwrap_or_else(|| settings.llm_model.trim().to_string());
                if model.is_empty() {
                    bail!("BYO LLM model is required (set llm_model or PIISCAN_LLM_MODEL)");
                }
                let endpoint = completions_url(&base_url)?;
                Ok(Some(Self {
                    backend,
                    endpoint,
                    model,
                    api_key: env_nonempty("PIISCAN_LLM_API_KEY"),
                    auth: AuthScheme::Bearer,
                    api_version: None,
                    client,
                }))
            }
            LlmBackend::Anthropic => {
                let configured_url = settings.llm_base_url.trim();
                let base_url = env_nonempty("ANTHROPIC_BASE_URL").unwrap_or_else(|| {
                    if configured_url.is_empty() {
                        "https://api.anthropic.com".to_string()
                    } else {
                        configured_url.to_string()
                    }
                });
                let model = env_nonempty("ANTHROPIC_MODEL")
                    .unwrap_or_else(|| settings.llm_model.trim().to_string());
                if model.is_empty() {
                    bail!("Anthropic model is required (set llm_model or ANTHROPIC_MODEL)");
                }
                let Some(api_key) = env_nonempty("ANTHROPIC_API_KEY")
                    .or_else(|| env_nonempty("PIISCAN_LLM_API_KEY"))
                else {
                    bail!("Anthropic requires ANTHROPIC_API_KEY (or PIISCAN_LLM_API_KEY)");
                };
                let endpoint = messages_url(&base_url)?;
                let api_version = env_nonempty("ANTHROPIC_API_VERSION")
                    .unwrap_or_else(|| "2026-10-21".to_string());
                Ok(Some(Self {
                    backend,
                    endpoint,
                    model,
                    api_key: Some(api_key),
                    auth: AuthScheme::Anthropic,
                    api_version: Some(api_version),
                    client,
                }))
            }
            LlmBackend::Alibaba => {
                let base_url = env_nonempty("DASHSCOPE_BASE_URL")
                    .unwrap_or_else(|| settings.llm_base_url.trim().to_string());
                if base_url.is_empty() {
                    bail!(
                        "Alibaba Model Studio base URL is required (set llm_base_url or DASHSCOPE_BASE_URL)"
                    );
                }
                let model = env_nonempty("DASHSCOPE_MODEL").unwrap_or_else(|| {
                    let configured = settings.llm_model.trim();
                    if configured.is_empty() {
                        "qwen3.8-max".to_string()
                    } else {
                        configured.to_string()
                    }
                });
                let Some(api_key) = env_nonempty("DASHSCOPE_API_KEY")
                    .or_else(|| env_nonempty("PIISCAN_LLM_API_KEY"))
                else {
                    bail!(
                        "Alibaba Model Studio requires DASHSCOPE_API_KEY (or PIISCAN_LLM_API_KEY)"
                    );
                };
                let endpoint = completions_url(&base_url)?;
                Ok(Some(Self {
                    backend,
                    endpoint,
                    model,
                    api_key: Some(api_key),
                    auth: AuthScheme::Bearer,
                    api_version: None,
                    client,
                }))
            }
            LlmBackend::None => unreachable!("none returned above"),
        }
    }

    pub fn backend(&self) -> LlmBackend {
        self.backend
    }

    pub fn model(&self) -> &str {
        &self.model
    }

    async fn post_json(&self, body: &impl Serialize) -> Result<Value> {
        let mut request = self.client.post(&self.endpoint).json(body);
        if let Some(key) = &self.api_key {
            request = match self.auth {
                AuthScheme::Bearer => request.header("Authorization", format!("Bearer {key}")),
                AuthScheme::Anthropic => {
                    let request = request.header("x-api-key", key).header(
                        "anthropic-version",
                        self.api_version.as_deref().unwrap_or("2026-10-21"),
                    );
                    request
                }
            };
        }
        let response = request
            .send()
            .await
            .map_err(|e| anyhow::anyhow!("external API request failed: {e}"))?;
        let status = response.status();
        if !status.is_success() {
            bail!("external API returned HTTP {status}");
        }
        response
            .json()
            .await
            .map_err(|_| anyhow::anyhow!("external API returned invalid JSON"))
    }

    async fn judge_completions(&self, item: &JudgeItem) -> Result<JudgeOutcome> {
        let request = JudgeRequest {
            id: item.id,
            column: item.column.clone(),
            masked_value: item.masked_value.clone(),
            candidates: item.candidates.clone(),
            context_note: item.context_note.clone(),
        };
        let body = serde_json::json!({
            "model": self.model.as_str(),
            "messages": [{"role": "user", "content": build_prompt(&request)}],
            "temperature": 0,
        });
        let value = self.post_json(&body).await?;
        let raw = completion_content(&value)?;
        let answer = parse_answer(&raw, &request);
        let chosen = match &answer {
            JudgeAnswer::Choice { pii, .. } => *pii,
            JudgeAnswer::Unparseable(_) => None,
        };
        Ok(JudgeOutcome {
            id: item.id,
            chosen,
            confidence: confidence_for(&answer),
            raw: String::new(),
        })
    }

    async fn judge_anthropic(&self, item: &JudgeItem) -> Result<JudgeOutcome> {
        let request = JudgeRequest {
            id: item.id,
            column: item.column.clone(),
            masked_value: item.masked_value.clone(),
            candidates: item.candidates.clone(),
            context_note: item.context_note.clone(),
        };
        let body = serde_json::json!({
            "model": self.model.as_str(),
            "max_tokens": 32,
            "messages": [{"role": "user", "content": build_prompt(&request)}],
        });
        let value = self.post_json(&body).await?;
        let raw = anthropic_content(&value)?;
        let answer = parse_answer(&raw, &request);
        let chosen = match &answer {
            JudgeAnswer::Choice { pii, .. } => *pii,
            JudgeAnswer::Unparseable(_) => None,
        };
        Ok(JudgeOutcome {
            id: item.id,
            chosen,
            confidence: confidence_for(&answer),
            raw: String::new(),
        })
    }

    async fn judge_jev(&self, item: &JudgeItem) -> Result<JudgeOutcome> {
        let (request, choices) = jev_request(item, &self.model);
        let value = self.post_json(&request).await?;
        parse_jev_outcome(item.id, value, &choices)
    }

    /// Model output is not propagated into scan results or reports.
    pub async fn judge_cells(&self, items: &[JudgeItem]) -> Result<Vec<JudgeOutcome>> {
        let mut outcomes = Vec::with_capacity(items.len());
        for item in items {
            let outcome = match self.backend {
                LlmBackend::Jevai => self.judge_jev(item).await?,
                LlmBackend::Byo | LlmBackend::Alibaba => self.judge_completions(item).await?,
                LlmBackend::Anthropic => self.judge_anthropic(item).await?,
                LlmBackend::None => bail!("no external review backend selected"),
            };
            outcomes.push(outcome);
        }
        Ok(outcomes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn serve_once(response: Value) -> (String, std::thread::JoinHandle<Value>) {
        use std::io::{BufRead as _, BufReader, Read as _, Write as _};

        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut request_line = String::new();
            reader.read_line(&mut request_line).unwrap();
            let mut content_length = 0usize;
            let mut headers = String::new();
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                if line == "\r\n" {
                    break;
                }
                if line.to_ascii_lowercase().starts_with("content-length:") {
                    content_length = line.split_once(':').unwrap().1.trim().parse().unwrap();
                }
                headers.push_str(&line);
            }
            let mut body = vec![0; content_length];
            reader.read_exact(&mut body).unwrap();
            let request: Value = serde_json::from_slice(&body).unwrap();
            let response = response.to_string();
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                response.len(),
                response
            )
            .unwrap();
            serde_json::json!({
                "request_line": request_line,
                "headers": headers,
                "body": request,
            })
        });
        (format!("http://{address}"), server)
    }

    #[test]
    fn completions_url_accepts_base_v1_and_full_endpoint() {
        assert_eq!(
            completions_url("http://127.0.0.1:8000").unwrap(),
            "http://127.0.0.1:8000/v1/chat/completions"
        );
        assert_eq!(
            completions_url("http://127.0.0.1:8000/v1/").unwrap(),
            "http://127.0.0.1:8000/v1/chat/completions"
        );
        assert_eq!(
            completions_url("https://example.com/v1/chat/completions").unwrap(),
            "https://example.com/v1/chat/completions"
        );
    }

    #[test]
    fn completions_url_rejects_credentials_and_queries() {
        assert!(completions_url("https://user:secret@example.com/v1").is_err());
        assert!(completions_url("https://example.com/v1?x=1").is_err());
    }

    #[test]
    fn completion_content_requires_a_string() {
        let value = serde_json::json!({"choices": [{"message": {"content": "A"}}]});
        assert_eq!(completion_content(&value).unwrap(), "A");
        assert!(completion_content(&serde_json::json!({"choices": []})).is_err());
    }

    #[test]
    fn messages_url_accepts_root_v1_and_full_endpoint() {
        assert_eq!(
            messages_url("https://api.anthropic.com").unwrap(),
            "https://api.anthropic.com/v1/messages"
        );
        assert_eq!(
            messages_url("https://api.anthropic.com/v1/").unwrap(),
            "https://api.anthropic.com/v1/messages"
        );
        assert_eq!(
            messages_url("https://api.anthropic.com/v1/messages").unwrap(),
            "https://api.anthropic.com/v1/messages"
        );
        assert!(messages_url("https://user:secret@example.com/v1").is_err());
    }

    #[test]
    fn alibaba_compatible_mode_url_is_preserved() {
        assert_eq!(
            completions_url(
                "https://workspace.ap-southeast-1.maas.aliyuncs.com/compatible-mode/v1"
            )
            .unwrap(),
            "https://workspace.ap-southeast-1.maas.aliyuncs.com/compatible-mode/v1/chat/completions"
        );
    }

    #[test]
    fn anthropic_content_requires_a_text_block() {
        let value = serde_json::json!({
            "content": [
                {"type": "thinking", "thinking": "ignore"},
                {"type": "text", "text": "A"}
            ]
        });
        assert_eq!(anthropic_content(&value).unwrap(), "A");
        assert!(anthropic_content(&serde_json::json!({"content": []})).is_err());
    }

    fn item() -> JudgeItem {
        JudgeItem {
            id: 7,
            column: "rrn".into(),
            masked_value: "9501**-1******".into(),
            candidates: vec![PiiType::Srn],
            context_note: "table: users".into(),
        }
    }

    #[test]
    fn systemone_url_accepts_root_v1_and_full_endpoint() {
        assert_eq!(
            systemone_url("https://api.typesafe.ai").unwrap(),
            "https://api.typesafe.ai/v1/systemone"
        );
        assert_eq!(
            systemone_url("https://api.typesafe.ai/v1/").unwrap(),
            "https://api.typesafe.ai/v1/systemone"
        );
        assert_eq!(
            systemone_url("https://api.typesafe.ai/v1/systemone").unwrap(),
            "https://api.typesafe.ai/v1/systemone"
        );
        assert!(systemone_url("https://user:secret@example.com/v1").is_err());
        assert!(systemone_url("https://example.com/v1/systemone?x=1").is_err());
    }

    #[test]
    fn jev_request_uses_native_choice_schema_and_masked_state() {
        let (request, choices) = jev_request(&item(), "jev-latest");
        let value = serde_json::to_value(&request).unwrap();
        assert_eq!(value["model"], "jev-latest");
        assert_eq!(value["state"]["masked_value"], "9501**-1******");
        assert_eq!(value["state"]["column"], "rrn");
        let question = &value["questions"]["pii_classification"];
        assert_eq!(question["type"], "choice");
        assert!(question["criteria"]["option_0"].is_string());
        assert!(question["criteria"]["none"].is_string());
        assert_eq!(choices.get("option_0"), Some(&Some(PiiType::Srn)));
        assert_eq!(choices.get("none"), Some(&None));
        assert!(!value.to_string().contains("950101"));
    }

    #[test]
    fn jev_response_maps_choice_confidence_and_none() {
        let (_, choices) = jev_request(&item(), "jev-latest");
        let response = serde_json::json!({
            "model": "jev-1.14.0",
            "answers": {
                "pii_classification": {
                    "type": "choice",
                    "choice": "option_0",
                    "confidence": 0.91,
                    "probabilities": {"option_0": 0.91, "none": 0.09}
                }
            },
            "usage": {"input_tokens": 10, "output_tokens": 2}
        });
        let outcome = parse_jev_outcome(7, response, &choices).unwrap();
        assert_eq!(outcome.id, 7);
        assert_eq!(outcome.chosen, Some(PiiType::Srn));
        assert_eq!(outcome.confidence, 0.91);

        let none_response = serde_json::json!({
            "answers": {
                "pii_classification": {
                    "type": "choice",
                    "choice": "none",
                    "confidence": 0.8,
                    "probabilities": {"option_0": 0.2, "none": 0.8}
                }
            }
        });
        let none = parse_jev_outcome(7, none_response, &choices).unwrap();
        assert_eq!(none.chosen, None);
        assert_eq!(none.confidence, 0.8);
    }

    #[tokio::test]
    async fn anthropic_http_round_trip_uses_messages_and_auth_headers() {
        let (base_url, server) = serve_once(serde_json::json!({
            "content": [{"type": "text", "text": "A"}]
        }));
        let client = ExternalLlmClient {
            backend: LlmBackend::Anthropic,
            endpoint: messages_url(&base_url).unwrap(),
            model: "claude-test".into(),
            api_key: Some("anthropic-key".into()),
            auth: AuthScheme::Anthropic,
            api_version: Some("2026-10-21".into()),
            client: Client::builder().build().unwrap(),
        };
        let outcomes = client.judge_cells(&[item()]).await.unwrap();
        let captured = server.join().unwrap();
        assert!(captured["request_line"]
            .as_str()
            .unwrap()
            .starts_with("POST /v1/messages "));
        let headers = captured["headers"].as_str().unwrap().to_ascii_lowercase();
        assert!(headers.contains("x-api-key: anthropic-key"));
        assert!(headers.contains("anthropic-version: 2026-10-21"));
        assert!(!headers.contains("authorization:"));
        assert_eq!(captured["body"]["model"], "claude-test");
        assert!(captured["body"]["messages"][0]["content"]
            .as_str()
            .unwrap()
            .contains("9501**-1******"));
        assert_eq!(outcomes[0].chosen, Some(PiiType::Srn));
    }

    #[tokio::test]
    async fn alibaba_http_round_trip_uses_compatible_mode_and_bearer_auth() {
        let (base_url, server) = serve_once(serde_json::json!({
            "choices": [{"message": {"content": "A"}}]
        }));
        let client = ExternalLlmClient {
            backend: LlmBackend::Alibaba,
            endpoint: completions_url(&format!("{base_url}/compatible-mode/v1")).unwrap(),
            model: "qwen3.8-max".into(),
            api_key: Some("dashscope-key".into()),
            auth: AuthScheme::Bearer,
            api_version: None,
            client: Client::builder().build().unwrap(),
        };
        let outcomes = client.judge_cells(&[item()]).await.unwrap();
        let captured = server.join().unwrap();
        assert!(captured["request_line"]
            .as_str()
            .unwrap()
            .starts_with("POST /compatible-mode/v1/chat/completions "));
        let headers = captured["headers"].as_str().unwrap().to_ascii_lowercase();
        assert!(headers.contains("authorization: bearer dashscope-key"));
        assert_eq!(captured["body"]["model"], "qwen3.8-max");
        assert_eq!(outcomes[0].chosen, Some(PiiType::Srn));
    }

    #[tokio::test]
    async fn jev_http_round_trip_uses_systemone_and_bearer_auth() {
        use std::io::{BufRead as _, BufReader, Read as _, Write as _};

        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut request_line = String::new();
            reader.read_line(&mut request_line).unwrap();
            assert!(request_line.starts_with("POST /v1/systemone "));

            let mut content_length = 0usize;
            let mut authorization = String::new();
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                if line == "\r\n" {
                    break;
                }
                let lower = line.to_ascii_lowercase();
                if lower.starts_with("content-length:") {
                    content_length = line.split_once(':').unwrap().1.trim().parse().unwrap();
                } else if lower.starts_with("authorization:") {
                    authorization = line;
                }
            }
            assert!(authorization
                .to_ascii_lowercase()
                .contains("bearer test-key"));
            let mut body = vec![0; content_length];
            reader.read_exact(&mut body).unwrap();
            let request: Value = serde_json::from_slice(&body).unwrap();
            assert_eq!(request["model"], "jev-latest");
            assert_eq!(request["state"]["masked_value"], "9501**-1******");
            assert_eq!(request["questions"]["pii_classification"]["type"], "choice");

            let response = serde_json::json!({
                "model": "jev-1.14.0",
                "answers": {
                    "pii_classification": {
                        "type": "choice",
                        "choice": "option_0",
                        "confidence": 0.91,
                        "probabilities": {"option_0": 0.91, "none": 0.09}
                    }
                },
                "usage": {"input_tokens": 10, "output_tokens": 2}
            })
            .to_string();
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                response.len(),
                response
            )
            .unwrap();
        });

        let client = ExternalLlmClient {
            backend: LlmBackend::Jevai,
            endpoint: systemone_url(&format!("http://{address}")).unwrap(),
            model: "jev-latest".into(),
            api_key: Some("test-key".into()),
            auth: AuthScheme::Bearer,
            api_version: None,
            client: Client::builder().build().unwrap(),
        };
        let result = client.judge_cells(&[item()]).await;
        server.join().unwrap();
        let outcomes = result.unwrap();
        assert_eq!(outcomes.len(), 1);
        assert_eq!(outcomes[0].chosen, Some(PiiType::Srn));
        assert_eq!(outcomes[0].confidence, 0.91);
    }

    #[tokio::test]
    async fn byo_http_round_trip_uses_completions_and_bearer_auth() {
        use std::io::{BufRead as _, BufReader, Read as _, Write as _};

        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut request_line = String::new();
            reader.read_line(&mut request_line).unwrap();
            assert!(request_line.starts_with("POST /v1/chat/completions "));

            let mut content_length = 0usize;
            let mut authorization = String::new();
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                if line == "\r\n" {
                    break;
                }
                let lower = line.to_ascii_lowercase();
                if lower.starts_with("content-length:") {
                    content_length = line.split_once(':').unwrap().1.trim().parse().unwrap();
                } else if lower.starts_with("authorization:") {
                    authorization = line;
                }
            }
            assert!(authorization
                .to_ascii_lowercase()
                .contains("bearer byo-key"));
            let mut body = vec![0; content_length];
            reader.read_exact(&mut body).unwrap();
            let request: Value = serde_json::from_slice(&body).unwrap();
            assert_eq!(request["model"], "byo-model");
            assert!(request["messages"][0]["content"]
                .as_str()
                .unwrap()
                .contains("9501**-1******"));

            let response = serde_json::json!({
                "choices": [{"message": {"content": "A"}}]
            })
            .to_string();
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                response.len(),
                response
            )
            .unwrap();
        });

        let client = ExternalLlmClient {
            backend: LlmBackend::Byo,
            endpoint: completions_url(&format!("http://{address}/v1")).unwrap(),
            model: "byo-model".into(),
            api_key: Some("byo-key".into()),
            auth: AuthScheme::Bearer,
            api_version: None,
            client: Client::builder().build().unwrap(),
        };
        let result = client.judge_cells(&[item()]).await;
        server.join().unwrap();
        let outcomes = result.unwrap();
        assert_eq!(outcomes.len(), 1);
        assert_eq!(outcomes[0].chosen, Some(PiiType::Srn));
        assert_eq!(outcomes[0].confidence, 0.75);
    }
}
