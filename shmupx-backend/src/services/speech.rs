//! Speech to text for the voice messages of the online co-op chat, through Google Cloud
//! Speech-to-Text. Only on Cloud Run, with the service account of the instance: nothing to keep as
//! a secret. The audio is not stored.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use base64::Engine;
use serde::Deserialize;
use serde_json::json;

use crate::error::AppError;

const RECOGNIZE_URL: &str = "https://speech.googleapis.com/v1/speech:recognize";
const METADATA_TOKEN_URL: &str = "http://metadata.google.internal/computeMetadata/v1/instance/service-accounts/default/token";

pub const SAMPLE_RATE: u32 = 16_000;
const WAV_HEADER_BYTES: usize = 44;
/// A voice message records 10 s; a little slack for the capture buffers.
const MAX_SECONDS: usize = 12;
pub const MAX_BODY_BYTES: usize = WAV_HEADER_BYTES + MAX_SECONDS * SAMPLE_RATE as usize * 2;
/// Each transcription costs money: a player gets this many per hour (counted per instance).
const PER_HOUR: usize = 30;

/// The audio samples of a voice message as the Client writes it: WAV, PCM, mono, 16 bits, 16 kHz.
pub fn samples_of(wav: &[u8]) -> Result<&[u8], AppError> {
    let invalid = || AppError::bad_request("áudio inválido");
    if wav.len() <= WAV_HEADER_BYTES || wav.len() > MAX_BODY_BYTES || &wav[..4] != b"RIFF" || &wav[8..16] != b"WAVEfmt " || &wav[36..40] != b"data" {
        return Err(invalid());
    }
    let u16_at = |at: usize| u16::from_le_bytes([wav[at], wav[at + 1]]);
    let rate = u32::from_le_bytes([wav[24], wav[25], wav[26], wav[27]]);
    if u16_at(20) != 1 || u16_at(22) != 1 || u16_at(34) != 16 || rate != SAMPLE_RATE {
        return Err(invalid());
    }
    Ok(&wav[WAV_HEADER_BYTES..])
}

/// Counts a transcription for `uid`; `false` when the player used up the hour.
fn allow(history: &mut HashMap<String, Vec<Instant>>, uid: &str, now: Instant) -> bool {
    history.retain(|_, times| {
        times.retain(|at| now.duration_since(*at) < Duration::from_secs(3600));
        !times.is_empty()
    });
    let times = history.entry(uid.to_string()).or_default();
    if times.len() >= PER_HOUR {
        return false;
    }
    times.push(now);
    true
}

pub fn check_quota(uid: &str) -> Result<(), AppError> {
    static HISTORY: OnceLock<Mutex<HashMap<String, Vec<Instant>>>> = OnceLock::new();
    let mut history = HISTORY.get_or_init(Default::default).lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if allow(&mut history, uid, Instant::now()) {
        Ok(())
    } else {
        Err(AppError::too_many_requests("muitas mensagens de voz nesta hora"))
    }
}

fn client() -> &'static reqwest::Client {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    CLIENT.get_or_init(|| reqwest::Client::builder().timeout(Duration::from_secs(20)).build().unwrap_or_default())
}

#[derive(Deserialize)]
struct Token {
    access_token: String,
}

async fn access_token() -> Result<String, AppError> {
    if std::env::var("K_SERVICE").is_err() {
        return Err(AppError::unavailable("mensagem de voz disponível só no servidor publicado"));
    }
    let response = client()
        .get(METADATA_TOKEN_URL)
        .header("Metadata-Flavor", "Google")
        .send()
        .await
        .and_then(|r| r.error_for_status())
        .map_err(|e| AppError::internal(format!("speech: no token from the metadata server: {e}")))?;
    response.json::<Token>().await.map(|t| t.access_token).map_err(|e| AppError::internal(format!("speech: unexpected token response: {e}")))
}

#[derive(Deserialize, Default)]
struct Recognition {
    #[serde(default)]
    results: Vec<ResultEntry>,
}

#[derive(Deserialize)]
struct ResultEntry {
    #[serde(default)]
    alternatives: Vec<Alternative>,
}

#[derive(Deserialize)]
struct Alternative {
    #[serde(default)]
    transcript: String,
}

fn text_of(recognition: Recognition) -> String {
    recognition
        .results
        .into_iter()
        .filter_map(|r| r.alternatives.into_iter().next())
        .map(|a| a.transcript.trim().to_string())
        .filter(|t| !t.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// What was said in `samples` (16 kHz mono PCM), in `language`; empty when nothing was understood.
pub async fn transcribe(samples: &[u8], language: &str) -> Result<String, AppError> {
    let token = access_token().await?;
    let body = json!({
        "config": {
            "encoding": "LINEAR16",
            "sampleRateHertz": SAMPLE_RATE,
            "languageCode": language,
            "model": "latest_short",
            "enableAutomaticPunctuation": true,
        },
        "audio": { "content": base64::engine::general_purpose::STANDARD.encode(samples) },
    });
    let response = client()
        .post(RECOGNIZE_URL)
        .bearer_auth(token)
        .json(&body)
        .send()
        .await
        .map_err(|e| AppError::internal(format!("speech: request failed: {e}")))?;
    let status = response.status();
    if !status.is_success() {
        let detail = response.text().await.unwrap_or_default();
        return Err(AppError::internal(format!("speech: HTTP {status}: {detail}")));
    }
    let recognition = response.json::<Recognition>().await.map_err(|e| AppError::internal(format!("speech: unexpected response: {e}")))?;
    Ok(text_of(recognition))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wav(rate: u32, channels: u16, data: &[u8]) -> Vec<u8> {
        let mut out = b"RIFF".to_vec();
        out.extend_from_slice(&(36 + data.len() as u32).to_le_bytes());
        out.extend_from_slice(b"WAVEfmt ");
        out.extend_from_slice(&16u32.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&channels.to_le_bytes());
        out.extend_from_slice(&rate.to_le_bytes());
        out.extend_from_slice(&(rate * 2).to_le_bytes());
        out.extend_from_slice(&2u16.to_le_bytes());
        out.extend_from_slice(&16u16.to_le_bytes());
        out.extend_from_slice(b"data");
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(data);
        out
    }

    #[test]
    fn takes_only_the_client_format() {
        assert_eq!(samples_of(&wav(16_000, 1, &[1, 2, 3, 4])).unwrap(), [1, 2, 3, 4]);
        assert!(samples_of(&wav(48_000, 1, &[0; 4])).is_err());
        assert!(samples_of(&wav(16_000, 2, &[0; 4])).is_err());
        assert!(samples_of(b"not audio").is_err());
        assert!(samples_of(&wav(16_000, 1, &vec![0; MAX_BODY_BYTES])).is_err());
    }

    #[test]
    fn limits_each_player_per_hour() {
        let mut history = HashMap::new();
        let start = Instant::now();
        assert!((0..PER_HOUR).all(|_| allow(&mut history, "alice", start)));
        assert!(!allow(&mut history, "alice", start));
        assert!(allow(&mut history, "bob", start));
        assert!(allow(&mut history, "alice", start + Duration::from_secs(3600)));
    }

    #[test]
    fn joins_the_recognized_parts() {
        let recognition: Recognition = serde_json::from_str(r#"{"results":[{"alternatives":[{"transcript":" vamos "}]},{"alternatives":[]},{"alternatives":[{"transcript":"agora"}]}]}"#).unwrap();
        assert_eq!(text_of(recognition), "vamos agora");
        assert_eq!(text_of(serde_json::from_str("{}").unwrap()), "");
    }
}
