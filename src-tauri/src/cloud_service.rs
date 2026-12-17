//! The cloud service new settings point at (card 162, ADR 0012). OpenAI turns
//! off `whisper-1` on 2027-02-26 and its replacement gives no phrase times, so
//! the default is Groq through the same OpenAI-compatible HTTP engine. Saved
//! settings are never rewritten to it.

pub(crate) const GROQ_BASE_URL: &str = "https://api.groq.com/openai/v1";
pub(crate) const GROQ_MODEL: &str = "whisper-large-v3-turbo";
