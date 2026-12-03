//! Brief through any OpenAI-compatible `/v1/chat/completions` service, a local
//! one (Ollama and the like) included.
//!
//! Error texts reach the UI, the log, the REST job record, SQLite and the
//! webhook: the key is cut out of everything the service said, and the address
//! is not named.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use async_trait::async_trait;
use reqwest::Url;
use serde_json::{json, Value};
use tokio_util::sync::CancellationToken;

use crate::brief_http::{self, RetryPolicy};
use crate::brief_provider::{
    anchor_prompt, anchors_of, design_doc, doc_frame_header, doc_prompt, fold_prompt, folded,
    frame_image, gate_decisions, gate_frame_header, gate_prompt, raw_excerpt, BriefAnchor,
    BriefDoc, BriefFrame, BriefProvider, FoldedSummary, FrameGateDecision, DOC_CLOSING,
    GATE_CLOSING,
};
use crate::pipeline::JOB_CANCELLED_MSG;
use crate::settings::BriefDocMode;

const SERVICE: &str = "Brief service";
/// A local model on a CPU may need many minutes for one answer.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(600);

/// Whether a request to `address` stays on this computer. Only `127.0.0.1`,
/// `localhost` and `::1`; the local network is outside.
pub(crate) fn is_local_address(address: &str) -> bool {
    Url::parse(address.trim()).is_ok_and(|url| {
        matches!(url.host_str(), Some("127.0.0.1" | "localhost" | "[::1]"))
    })
}

/// The chat completions address for what the user typed. The error does not
/// repeat the input: it may carry a password.
fn endpoint(address: &str) -> Result<Url, String> {
    let refused = || {
        "The Brief service address must look like http://host:port/v1 (without a user name or \
         password). Check it in Settings → Brief / FDD."
            .to_string()
    };
    let mut url = Url::parse(address.trim()).map_err(|_| refused())?;
    if !matches!(url.scheme(), "http" | "https")
        || !url.has_host()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err(refused());
    }
    let path = url.path().trim_end_matches('/').to_string();
    let path = if path.ends_with("/chat/completions") {
        path
    } else if path.is_empty() {
        "/v1/chat/completions".to_string()
    } else {
        format!("{path}/chat/completions")
    };
    url.set_path(&path);
    Ok(url)
}

/// Why a request gave no text.
enum Failure {
    /// The service refused the screenshots.
    NoImages,
    Other(String),
}

impl Failure {
    fn message(self) -> String {
        match self {
            Failure::NoImages => format!("{SERVICE} does not accept images"),
            Failure::Other(message) => message,
        }
    }
}

/// What a model without vision answers to a request with pictures.
fn refuses_images(status: u16, body: &str) -> bool {
    let body = body.to_ascii_lowercase();
    matches!(status, 400 | 415 | 422 | 500 | 501)
        && ["image", "vision", "multimodal", "multi-modal", "must be a string"]
            .iter()
            .any(|word| body.contains(word))
}

/// The JSON object in an answer: models wrap it in reasoning, fences or words.
fn json_part(text: &str) -> &str {
    let text = text.rsplit("</think>").next().unwrap_or(text);
    match (text.find('{'), text.rfind('}')) {
        (Some(start), Some(end)) if start < end => &text[start..=end],
        _ => text.trim(),
    }
}

pub(crate) struct OpenAiProvider {
    http: reqwest::Client,
    url: Url,
    model: String,
    key: Option<String>,
    mode: BriefDocMode,
    local: bool,
    notice: Option<String>,
    retry: RetryPolicy,
    timeout: Duration,
    /// Set once the service refused a screenshot: it gets none from then on.
    no_images: AtomicBool,
}

impl OpenAiProvider {
    pub(crate) fn new(
        address: &str,
        model: &str,
        key: Option<String>,
        mode: BriefDocMode,
    ) -> Result<Self, String> {
        let url = endpoint(address)?;
        let model = model.trim();
        if model.is_empty() {
            return Err(
                "Name the model of the Brief service in Settings → Brief / FDD.".to_string(),
            );
        }
        let local = is_local_address(address);
        let mut builder = crate::gemini_http::same_origin_builder();
        if local {
            // A proxy set on this computer must not carry the text away.
            builder = builder.no_proxy();
        }
        Ok(Self {
            http: builder
                .build()
                .map_err(|e| format!("{SERVICE} client: {}", e.without_url()))?,
            url,
            model: model.to_string(),
            key: key.map(|k| k.trim().to_string()).filter(|k| !k.is_empty()),
            mode,
            local,
            notice: None,
            retry: RetryPolicy::default(),
            timeout: REQUEST_TIMEOUT,
            no_images: AtomicBool::new(false),
        })
    }

    /// Something to tell the user before the run, besides where the text goes.
    pub(crate) fn with_notice(mut self, notice: Option<String>) -> Self {
        self.notice = notice;
        self
    }

    #[cfg(test)]
    pub(crate) fn with_retry_delay(mut self, delay: Duration) -> Self {
        self.retry.delay = delay;
        self.retry.max_delay = delay;
        self
    }

    #[cfg(test)]
    pub(crate) fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    fn excerpt(&self, raw: &str, max_bytes: usize) -> String {
        raw_excerpt(raw, self.key.as_deref().unwrap_or(""), max_bytes)
    }

    fn transport(&self, error: reqwest::Error) -> Failure {
        Failure::Other(if error.is_timeout() {
            format!(
                "{SERVICE} did not answer within {} s",
                self.timeout.as_secs().max(1)
            )
        } else {
            format!("{SERVICE} request failed: {}", error.without_url())
        })
    }

    async fn request(&self, content: Value, with_images: bool) -> Result<String, Failure> {
        let body = json!({
            "model": self.model,
            "messages": [{"role": "user", "content": content}],
            "stream": false,
        });
        let mut request = self
            .http
            .post(self.url.clone())
            .timeout(self.timeout)
            .json(&body);
        if let Some(key) = &self.key {
            // Marked sensitive by reqwest.
            request = request.bearer_auth(key);
        }
        let response = brief_http::send(request, self.retry)
            .await
            .map_err(|e| self.transport(e))?;
        let status = response.status();
        let text = response.text().await.map_err(|e| self.transport(e))?;
        if status.as_u16() == 429 {
            return Err(Failure::Other(format!(
                "{SERVICE} rate limit hit. Wait and retry."
            )));
        }
        if !status.is_success() {
            if with_images && refuses_images(status.as_u16(), &text) {
                return Err(Failure::NoImages);
            }
            let what = match status.as_u16() {
                401 | 403 => "rejected the key",
                _ => "error",
            };
            return Err(Failure::Other(format!(
                "{SERVICE} {what} ({status}): {}",
                self.excerpt(&text, 400)
            )));
        }

        let answer: Value = serde_json::from_str(&text).map_err(|e| {
            Failure::Other(format!(
                "{SERVICE} answer is not JSON: {e}\nRaw: {}",
                self.excerpt(&text, 400)
            ))
        })?;
        let choice = &answer["choices"][0];
        if let Some(reason) = choice["finish_reason"].as_str().filter(|r| *r != "stop") {
            return Err(Failure::Other(format!(
                "{SERVICE} did not complete the answer: {}",
                self.excerpt(reason, 80)
            )));
        }
        match choice["message"]["content"].as_str() {
            Some(content) if !content.trim().is_empty() => Ok(content.to_string()),
            _ => Err(Failure::Other(format!("{SERVICE} returned no text"))),
        }
    }

    /// [`Self::request`] that Stop ends, the wait between attempts included.
    async fn chat(
        &self,
        content: Value,
        with_images: bool,
        cancel: &CancellationToken,
    ) -> Result<String, Failure> {
        tokio::select! {
            biased;
            _ = cancel.cancelled() => Err(Failure::Other(JOB_CANCELLED_MSG.to_string())),
            result = self.request(content, with_images) => result,
        }
    }

    fn parse(&self, text: &str) -> Result<Value, String> {
        serde_json::from_str(json_part(text)).map_err(|e| {
            format!(
                "{SERVICE} answer is not JSON: {e}\nRaw: {}",
                self.excerpt(text, 400)
            )
        })
    }

    /// The message with the screenshots as pictures, if any of them could be read.
    fn with_pictures(
        intro: String,
        frames: &[BriefFrame],
        header: fn(&BriefFrame) -> String,
        closing: &str,
    ) -> Option<Value> {
        let mut parts = vec![json!({"type": "text", "text": intro})];
        let mut pictures = 0;
        for frame in frames {
            parts.push(json!({"type": "text", "text": header(frame)}));
            if let Ok((mime, data)) = frame_image(frame) {
                pictures += 1;
                parts.push(json!({
                    "type": "image_url",
                    "image_url": {"url": format!("data:{mime};base64,{data}")}
                }));
            }
        }
        parts.push(json!({"type": "text", "text": closing}));
        (pictures > 0).then(|| Value::Array(parts))
    }

    fn document(&self, text: &str, source_name: &str) -> Result<BriefDoc, String> {
        design_doc(&self.parse(text)?, source_name, self.mode)
            .ok_or_else(|| format!("{SERVICE} returned an empty design document"))
    }
}

#[async_trait]
impl BriefProvider for OpenAiProvider {
    async fn detect_moments(
        &self,
        transcript: &str,
        min_anchors: usize,
        max_anchors: usize,
        cancel: &CancellationToken,
    ) -> Result<Vec<BriefAnchor>, String> {
        let prompt = anchor_prompt(self.mode, transcript, min_anchors, max_anchors);
        let text = self
            .chat(Value::String(prompt), false, cancel)
            .await
            .map_err(Failure::message)?;
        anchors_of(&self.parse(&text)?)
    }

    async fn generate_doc(
        &self,
        transcript: &str,
        frames: &[BriefFrame],
        source_name: &str,
        cancel: &CancellationToken,
    ) -> Result<BriefDoc, String> {
        let intro = doc_prompt(self.mode, source_name, transcript);
        let mut without_frames = !frames.is_empty() && self.no_images.load(Ordering::Relaxed);
        if !without_frames {
            if let Some(content) =
                Self::with_pictures(intro.clone(), frames, doc_frame_header, DOC_CLOSING)
            {
                match self.chat(content, true, cancel).await {
                    Ok(text) => return self.document(&text, source_name),
                    Err(Failure::NoImages) => {
                        self.no_images.store(true, Ordering::Relaxed);
                        without_frames = true;
                    }
                    Err(other) => return Err(other.message()),
                }
            }
        }
        let content = Value::String(format!("{intro}{DOC_CLOSING}"));
        let text = self
            .chat(content, false, cancel)
            .await
            .map_err(Failure::message)?;
        let mut doc = self.document(&text, source_name)?;
        doc.without_frames = without_frames;
        Ok(doc)
    }

    async fn gate_frames(
        &self,
        frames: &[BriefFrame],
        cancel: &CancellationToken,
    ) -> Result<Vec<FrameGateDecision>, String> {
        let intro = gate_prompt(frames.len());
        let Some(content) =
            Self::with_pictures(intro, frames, gate_frame_header, GATE_CLOSING)
        else {
            return Ok(gate_decisions(&Value::Null, frames));
        };
        let text = match self.chat(content, true, cancel).await {
            Ok(text) => text,
            Err(Failure::NoImages) => {
                self.no_images.store(true, Ordering::Relaxed);
                return Err(Failure::NoImages.message());
            }
            Err(other) => return Err(other.message()),
        };
        Ok(gate_decisions(&self.parse(&text)?, frames))
    }

    async fn fold_summaries(
        &self,
        summaries: &str,
        cancel: &CancellationToken,
    ) -> Result<FoldedSummary, String> {
        let prompt = Value::String(fold_prompt(summaries));
        let text = self
            .chat(prompt, false, cancel)
            .await
            .map_err(Failure::message)?;
        folded(&self.parse(&text)?).ok_or_else(|| format!("{SERVICE} returned no summary"))
    }

    fn notices(&self) -> Vec<String> {
        let destination = if self.local {
            "The Brief service is on this computer: the text does not leave this computer."
                .to_string()
        } else {
            format!(
                "The Brief service is external: the transcript and screenshots are sent to {}.",
                self.url.host_str().unwrap_or("it")
            )
        };
        self.notice.iter().cloned().chain([destination]).collect()
    }

    async fn check(&self, cancel: &CancellationToken) -> Result<(), String> {
        let prompt = Value::String("Reply with the single word: ok".to_string());
        self.chat(prompt, false, cancel)
            .await
            .map(|_| ())
            .map_err(Failure::message)
    }
}
