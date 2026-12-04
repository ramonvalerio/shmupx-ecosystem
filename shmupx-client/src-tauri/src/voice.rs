//! Voice message of the online co-op chat: the player presses a button, the default microphone is
//! recorded for a few seconds and the backend turns the recording into text. The microphone is only
//! open during that recording.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::SampleFormat;
use tauri::{AppHandle, Manager};

use crate::util::travar;

/// What the speech recognition takes: 16 kHz, mono, 16 bits.
const SAMPLE_RATE: u32 = 16_000;
const MAX_SECONDS: u32 = 10;
/// A recording whose loudest sample stays below this has nothing said in it.
const SILENCE_PEAK: i16 = 600;

/// One recording at a time: the button pressed again while the microphone is open does nothing.
static RECORDING: AtomicBool = AtomicBool::new(false);

/// Errors the interface turns into player-facing text.
const NO_MICROPHONE: &str = "VOICE_NO_MICROPHONE";
const SILENT: &str = "VOICE_SILENT";
const NOT_UNDERSTOOD: &str = "VOICE_NOT_UNDERSTOOD";
const UNAVAILABLE: &str = "VOICE_UNAVAILABLE";
const BUSY: &str = "VOICE_BUSY";

/// Records `seconds` of the default microphone and returns what was said, in `language`
/// (`pt-BR` or `en-US`).
#[tauri::command]
pub async fn voice_message(app: AppHandle, seconds: u32, language: String) -> Result<String, String> {
    if RECORDING.swap(true, Ordering::SeqCst) {
        return Err(BUSY.into());
    }
    let recorded = tauri::async_runtime::spawn_blocking(move || record(Duration::from_secs(u64::from(seconds.clamp(1, MAX_SECONDS))))).await;
    RECORDING.store(false, Ordering::SeqCst);
    let samples = recorded.map_err(|e| e.to_string())?.map_err(|e| {
        log::warn!("voice: {e}");
        NO_MICROPHONE.to_string()
    })?;
    if is_silent(&samples) {
        return Err(SILENT.into());
    }
    let Some(token) = app.state::<crate::session::SessionState>().snapshot().token else { return Err(UNAVAILABLE.into()) };
    let language = if language.starts_with("en") { "en-US" } else { "pt-BR" };
    match crate::net::backend::transcribe(&token, language, wav(&samples)).await {
        Ok(text) if text.trim().is_empty() => Err(NOT_UNDERSTOOD.into()),
        Ok(text) => Ok(text.trim().to_string()),
        Err((status, e)) => {
            log::warn!("voice: transcription failed ({status:?}): {e}");
            Err(UNAVAILABLE.into())
        }
    }
}

/// The default microphone for `duration`, as 16 kHz mono. Runs on the calling thread: a
/// `cpal::Stream` cannot change threads.
fn record(duration: Duration) -> Result<Vec<i16>, String> {
    let device = cpal::default_host().default_input_device().ok_or("no input device")?;
    let config = device.default_input_config().map_err(|e| format!("input device unavailable: {e}"))?;
    let channels = usize::from(config.channels().max(1));
    let rate = config.sample_rate().0;
    let stream_config = config.config();
    let captured = Arc::new(Mutex::new(Vec::<f32>::new()));
    let sink = captured.clone();
    let push = move |frames: &mut dyn Iterator<Item = f32>| travar(&sink).extend(frames);
    let on_error = |e| log::warn!("voice: input stream error: {e}");
    let mono = |frame: &[f32]| frame.iter().sum::<f32>() / frame.len() as f32;
    let stream = match config.sample_format() {
        SampleFormat::F32 => device.build_input_stream(&stream_config, move |data: &[f32], _| push(&mut data.chunks(channels).map(mono)), on_error, None),
        SampleFormat::I16 => device.build_input_stream(
            &stream_config,
            move |data: &[i16], _| push(&mut data.chunks(channels).map(|f| f.iter().map(|&s| f32::from(s) / 32768.0).sum::<f32>() / f.len() as f32)),
            on_error,
            None,
        ),
        SampleFormat::U16 => device.build_input_stream(
            &stream_config,
            move |data: &[u16], _| push(&mut data.chunks(channels).map(|f| f.iter().map(|&s| (f32::from(s) - 32768.0) / 32768.0).sum::<f32>() / f.len() as f32)),
            on_error,
            None,
        ),
        other => return Err(format!("unsupported sample format {other:?}")),
    }
    .map_err(|e| format!("could not open the microphone: {e}"))?;
    stream.play().map_err(|e| format!("could not start the microphone: {e}"))?;
    std::thread::sleep(duration);
    drop(stream);
    let samples = std::mem::take(&mut *travar(&captured));
    if samples.is_empty() {
        return Err("the microphone delivered no audio".into());
    }
    Ok(resample(&samples, rate))
}

/// Linear resampling to [`SAMPLE_RATE`], averaging when the source rate is higher.
fn resample(samples: &[f32], from: u32) -> Vec<i16> {
    let step = f64::from(from) / f64::from(SAMPLE_RATE);
    let length = (samples.len() as f64 / step) as usize;
    (0..length)
        .map(|i| {
            let start = i as f64 * step;
            let value = if step > 1.0 {
                let from = start as usize;
                let to = ((start + step) as usize).clamp(from + 1, samples.len());
                samples[from..to].iter().sum::<f32>() / (to - from) as f32
            } else {
                let index = start as usize;
                let next = samples[(index + 1).min(samples.len() - 1)];
                samples[index] + (next - samples[index]) * (start - index as f64) as f32
            };
            (value.clamp(-1.0, 1.0) * f32::from(i16::MAX)) as i16
        })
        .collect()
}

fn is_silent(samples: &[i16]) -> bool {
    samples.iter().all(|s| s.unsigned_abs() < SILENCE_PEAK.unsigned_abs())
}

/// A WAV file (PCM, mono, 16 bits at [`SAMPLE_RATE`]).
fn wav(samples: &[i16]) -> Vec<u8> {
    let data_bytes = (samples.len() * 2) as u32;
    let mut out = Vec::with_capacity(44 + data_bytes as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_bytes).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM
    out.extend_from_slice(&1u16.to_le_bytes()); // mono
    out.extend_from_slice(&SAMPLE_RATE.to_le_bytes());
    out.extend_from_slice(&(SAMPLE_RATE * 2).to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_bytes.to_le_bytes());
    for sample in samples {
        out.extend_from_slice(&sample.to_le_bytes());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resamples_to_16_khz() {
        let one_second = vec![0.5f32; 48_000];
        let out = resample(&one_second, 48_000);
        assert_eq!(out.len(), 16_000);
        assert!(out.iter().all(|&s| (16_000..16_500).contains(&s)));
        assert_eq!(resample(&vec![0.0f32; 8_000], 8_000).len(), 16_000);
    }

    #[test]
    fn silence_is_told_apart_from_speech() {
        assert!(is_silent(&[0, 120, -300]));
        assert!(!is_silent(&[0, 4_000, 0]));
        assert!(!is_silent(&[i16::MIN]));
    }

    #[test]
    fn writes_a_wav_header() {
        let file = wav(&[1, -1]);
        assert_eq!(&file[..4], b"RIFF");
        assert_eq!(&file[8..16], b"WAVEfmt ");
        assert_eq!(file.len(), 48);
        assert_eq!(u32::from_le_bytes(file[40..44].try_into().unwrap()), 4);
    }

    /// Records this PC's microphone: `cargo test -- --ignored records_this_pc_microphone --nocapture`.
    #[test]
    #[ignore = "opens this PC's microphone"]
    fn records_this_pc_microphone() {
        let samples = record(Duration::from_secs(2)).expect("recording");
        println!("{} samples, peak {}", samples.len(), samples.iter().map(|s| s.unsigned_abs()).max().unwrap_or(0));
    }
}
