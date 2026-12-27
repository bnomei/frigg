//! Shared HTTP transport, retry backoff, and diagnostic redaction for embedding providers.
//!
//! Wraps reqwest calls with bounded retries and redacts secrets from failure diagnostics so
//! OpenAI and Google providers report comparable transport errors.

use std::time::Duration;

use async_trait::async_trait;
use reqwest::{Client, ClientBuilder, Method};

use super::*;

/// Starts an HTTP client whose TLS uses `ring`.
///
/// reqwest is compiled without a default crypto provider and panics when a client is built before
/// one is installed, so every client in the process has to start here.
pub fn http_client_builder() -> ClientBuilder {
    // Fails only when a provider is already installed, which is the state this needs.
    let _ = rustls::crypto::ring::default_provider().install_default();
    Client::builder()
}

#[derive(Debug, Clone)]
pub(super) struct HttpRequest {
    pub(super) method: Method,
    pub(super) url: String,
    pub(super) headers: Vec<(String, String)>,
    pub(super) body: serde_json::Value,
    pub(super) timeout: Duration,
    pub(super) diagnostics: HttpRequestDiagnostics,
}

#[derive(Debug, Clone)]
pub(super) struct HttpResponse {
    pub(super) status_code: u16,
    pub(super) body: String,
}

#[derive(Debug, Clone)]
pub(super) struct HttpTransportError {
    pub(super) message: String,
    pub(super) retryability: Retryability,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct HttpRequestDiagnostics {
    pub(super) provider: EmbeddingProviderKind,
    pub(super) model: String,
    pub(super) input_count: usize,
    pub(super) input_chars_total: usize,
    pub(super) max_input_chars: usize,
    pub(super) body_bytes: usize,
    pub(super) body_blake3: String,
    pub(super) trace_id: Option<String>,
    raw_inputs: Vec<String>,
}

impl HttpRequestDiagnostics {
    /// Captures batch size, body hash, and raw inputs for redacted failure diagnostics.
    pub(super) fn from_request(
        provider: EmbeddingProviderKind,
        request: &EmbeddingRequest,
        body: &serde_json::Value,
    ) -> EmbeddingResult<Self> {
        let body_bytes = serde_json::to_vec(body).map_err(|error| {
            EmbeddingError::Provider(ProviderFailure::non_retryable(
                provider,
                format!("failed to serialize request diagnostics payload: {error}"),
                Some("request_serialization_failed".to_string()),
                None,
                request.trace_id.clone(),
            ))
        })?;
        let input_chars_total = request.input.iter().map(|item| item.chars().count()).sum();
        let max_input_chars = request
            .input
            .iter()
            .map(|item| item.chars().count())
            .max()
            .unwrap_or(0);

        Ok(Self {
            provider,
            model: request.model.clone(),
            input_count: request.input.len(),
            input_chars_total,
            max_input_chars,
            body_bytes: body_bytes.len(),
            body_blake3: blake3::hash(&body_bytes).to_hex().to_string(),
            trace_id: request.trace_id.clone(),
            raw_inputs: request.input.clone(),
        })
    }
}

impl std::fmt::Display for HttpRequestDiagnostics {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "request_context{{model={}, inputs={}, input_chars_total={}, max_input_chars={}, body_bytes={}, body_blake3={}",
            self.model,
            self.input_count,
            self.input_chars_total,
            self.max_input_chars,
            self.body_bytes,
            self.body_blake3,
        )?;
        if let Some(trace_id) = &self.trace_id {
            write!(f, ", trace_id={trace_id}")?;
        }
        write!(f, "}}")
    }
}

impl HttpTransportError {
    pub(super) fn retryable(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            retryability: Retryability::Retryable,
        }
    }

    pub(super) fn non_retryable(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            retryability: Retryability::NonRetryable,
        }
    }
}

/// Appends redacted request context to a failure message (API keys and raw inputs scrubbed).
pub(super) fn append_request_diagnostics_with_secrets(
    message: impl AsRef<str>,
    diagnostics: &HttpRequestDiagnostics,
    secrets: &[&str],
) -> String {
    let message = sanitize_diagnostic_message(message.as_ref(), diagnostics, secrets);
    format!("{} {}", message, diagnostics)
}

fn sanitize_diagnostic_message(
    message: &str,
    diagnostics: &HttpRequestDiagnostics,
    secrets: &[&str],
) -> String {
    let mut sanitized = message.to_string();

    for secret in secrets.iter().copied().filter(|secret| !secret.is_empty()) {
        sanitized = sanitized.replace(secret, "[REDACTED_API_KEY]");
    }

    for input in diagnostics
        .raw_inputs
        .iter()
        .filter(|input| !input.trim().is_empty())
    {
        sanitized = sanitized.replace(input, "[REDACTED_INPUT]");
    }

    redact_key_bearing_url_parameters(&sanitized)
}

fn redact_key_bearing_url_parameters(message: &str) -> String {
    const SECRET_PARAMS: &[&str] = &[
        "key",
        "api_key",
        "apikey",
        "access_token",
        "token",
        "client_secret",
    ];

    let mut output = String::with_capacity(message.len());
    let mut chars = message.char_indices().peekable();
    while let Some((index, ch)) = chars.next() {
        output.push(ch);
        if ch != '?' && ch != '&' {
            continue;
        }

        let key_start = index + ch.len_utf8();
        let mut key_end = key_start;
        while let Some(&(next_index, next_ch)) = chars.peek() {
            if next_ch == '=' || next_ch == '&' || next_ch.is_whitespace() {
                break;
            }
            key_end = next_index + next_ch.len_utf8();
            output.push(next_ch);
            chars.next();
        }

        let key = &message[key_start..key_end];
        if !matches!(chars.peek(), Some(&(_, '='))) {
            continue;
        }

        output.push('=');
        chars.next();

        let is_secret = SECRET_PARAMS
            .iter()
            .any(|secret_param| key.eq_ignore_ascii_case(secret_param));
        if is_secret {
            output.push_str("[REDACTED]");
            while let Some(&(_, value_ch)) = chars.peek() {
                if value_ch == '&' || value_ch.is_whitespace() || value_ch == ')' || value_ch == '}'
                {
                    break;
                }
                chars.next();
            }
        }
    }

    output
}

/// Injectable HTTP executor so embedding providers can be unit-tested without real network I/O.
#[async_trait]
pub(super) trait HttpExecutor: Send + Sync {
    async fn execute(&self, request: HttpRequest) -> Result<HttpResponse, HttpTransportError>;
}

/// Production [`HttpExecutor`] backed by a shared reqwest client.
#[derive(Clone)]
pub(super) struct ReqwestHttpExecutor {
    client: Client,
}

impl ReqwestHttpExecutor {
    pub(super) fn new() -> Self {
        Self {
            client: http_client_builder()
                .build()
                .expect("HTTP client with the ring TLS provider should build"),
        }
    }
}

#[async_trait]
impl HttpExecutor for ReqwestHttpExecutor {
    async fn execute(&self, request: HttpRequest) -> Result<HttpResponse, HttpTransportError> {
        let HttpRequest {
            method,
            url,
            headers,
            body,
            timeout,
            ..
        } = request;
        let mut builder = self
            .client
            .request(method, url)
            .timeout(timeout)
            .json(&body);

        for (name, value) in headers {
            builder = builder.header(name, value);
        }

        let response = builder.send().await.map_err(map_reqwest_error)?;
        let status_code = response.status().as_u16();
        let body = response.text().await.map_err(map_reqwest_error)?;

        Ok(HttpResponse { status_code, body })
    }
}

/// Injectable sleep for retry backoff so tests can advance without wall-clock delays.
#[async_trait]
pub(super) trait BackoffSleeper: Send + Sync {
    async fn sleep(&self, duration: Duration);
}

/// Production sleeper using `tokio::time::sleep`.
#[derive(Clone, Default)]
pub(super) struct TokioSleeper;

#[async_trait]
impl BackoffSleeper for TokioSleeper {
    async fn sleep(&self, duration: Duration) {
        tokio::time::sleep(duration).await;
    }
}

fn map_reqwest_error(error: reqwest::Error) -> HttpTransportError {
    let retryable = error.is_timeout() || error.is_connect() || error.is_body();
    if retryable {
        HttpTransportError::retryable(error.to_string())
    } else {
        HttpTransportError::non_retryable(error.to_string())
    }
}

/// Classifies HTTP status codes shared by OpenAI/Google providers for retry decisions.
pub(super) fn status_retryability(status_code: u16) -> Retryability {
    if matches!(status_code, 408 | 409 | 425 | 429 | 500 | 502 | 503 | 504) {
        Retryability::Retryable
    } else {
        Retryability::NonRetryable
    }
}

/// Builds usage metadata when either token count is present; otherwise returns `None`.
pub(super) fn usage_from_counts(
    prompt_tokens: Option<u64>,
    total_tokens: Option<u64>,
) -> Option<EmbeddingUsage> {
    if prompt_tokens.is_some() || total_tokens.is_some() {
        Some(EmbeddingUsage {
            prompt_tokens,
            total_tokens,
        })
    } else {
        None
    }
}
