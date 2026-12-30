//! クラウドの提供者と、HTTP の呼び出し。
use serde_json::Value;
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use ureq::tls::TlsConfig;
use ureq::{Agent, RequestBuilder};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Service {
    Gemini,
    OpenAi,
    Claude,
}

impl Service {
    pub const ALL: [Self; 3] = [Self::Gemini, Self::OpenAi, Self::Claude];

    pub fn name(self) -> &'static str {
        match self {
            Self::Gemini => "Gemini",
            Self::OpenAi => "OpenAI",
            Self::Claude => "Claude",
        }
    }

    /// キーチェーンでの項目名。
    pub fn account(self) -> &'static str {
        match self {
            Self::Gemini => "gemini",
            Self::OpenAi => "openai",
            Self::Claude => "claude",
        }
    }

    /// 認証のヘッダー。キーを URL に入れない（記録に残りやすいため）。
    pub(crate) fn headers(self, key: &str) -> Vec<(&'static str, String)> {
        match self {
            Self::Gemini => vec![("x-goog-api-key", key.into())],
            Self::OpenAi => vec![("authorization", format!("Bearer {key}"))],
            Self::Claude => vec![("x-api-key", key.into()), ("anthropic-version", "2023-06-01".into())],
        }
    }
}

/// TLS の暗号の部品をプロセスで 1 回だけ決める。
pub(crate) fn provider() -> Arc<rustls::crypto::CryptoProvider> {
    static PROVIDER: OnceLock<Arc<rustls::crypto::CryptoProvider>> = OnceLock::new();
    Arc::clone(PROVIDER.get_or_init(|| {
        let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
        Arc::new(rustls::crypto::aws_lc_rs::default_provider())
    }))
}

pub(crate) fn agent(timeout: Duration) -> Agent {
    let tls = TlsConfig::builder().unversioned_rustls_crypto_provider(provider()).build();
    Agent::config_builder()
        .tls_config(tls)
        .timeout_global(Some(timeout))
        .http_status_as_error(false)
        .build()
        .into()
}

pub(crate) fn with_headers<B>(mut request: RequestBuilder<B>, service: Service, key: &str) -> RequestBuilder<B> {
    for (name, value) in service.headers(key) {
        request = request.header(name, value);
    }
    request
}

/// 応答を JSON にする。失敗なら理由（英語、短く）。
pub(crate) fn answer(
    service: Service,
    response: Result<ureq::http::Response<ureq::Body>, ureq::Error>,
) -> Result<Value, String> {
    let name = service.name();
    let mut response = response.map_err(|e| match e {
        ureq::Error::Timeout(_) => format!("{name} did not answer in time"),
        _ => format!("{name} could not be reached"),
    })?;
    let status = response.status().as_u16();
    let body: Value = response.body_mut().read_json().unwrap_or_default();
    if status == 200 { Ok(body) } else { Err(refusal(service, status, &body)) }
}

pub(crate) fn refusal(service: Service, status: u16, body: &Value) -> String {
    let name = service.name();
    let message = body["error"]["message"].as_str().unwrap_or_default();
    match status {
        401 | 403 => format!("{name} refused the API key"),
        400 if message.contains("API key") => format!("{name} refused the API key"),
        429 => format!("{name}: the rate or spending limit is reached"),
        _ if message.is_empty() => format!("{name} answered with an error ({status})"),
        _ => format!("{name}: {}", message.chars().take(120).collect::<String>()),
    }
}

/// キーが有効で、使うモデルを呼べるかを確かめる（料金はかからない）。
pub fn check_key(service: Service, key: &str) -> Result<(), String> {
    let url = match service {
        Service::Gemini => "https://generativelanguage.googleapis.com/v1beta/models/gemini-transcribe-live-1",
        Service::OpenAi => "https://api.openai.com/v1/models/gpt-live-transcribe",
        Service::Claude => "https://api.anthropic.com/v1/models/claude-haiku-5-5",
    };
    let agent = agent(Duration::from_secs(15));
    answer(service, with_headers(agent.get(url), service, key).call()).map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn errors_become_short_reasons() {
        let body = json!({"error": {"message": "API key not valid. Please pass a valid API key."}});
        assert_eq!(refusal(Service::Gemini, 400, &body), "Gemini refused the API key");
        assert_eq!(refusal(Service::Claude, 401, &Value::Null), "Claude refused the API key");
        assert_eq!(refusal(Service::OpenAi, 500, &Value::Null), "OpenAI answered with an error (500)");
        assert_eq!(refusal(Service::OpenAi, 404, &json!({"error": {"message": "No model"}})), "OpenAI: No model");
    }
}
