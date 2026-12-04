//! Replays of ranked runs. When a run validated by the game's memory is submitted, the controls
//! recording of its match (see `transmissao`) is kept in `user-data/replays` as proof of the run, and
//! the one of an online record is uploaded to the backend. Watching a replay opens this PC's engine as
//! a viewer, which plays the match again from the same start state.

use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use tauri::{AppHandle, Manager};

use super::transmissao::{self, Viewer};
use crate::net::backend::{self, ReplayUploadError};

const REPLAY_EXTENSION: &str = "sxr";
/// Marks a replay still to be sent to the backend.
const UPLOAD_MARKER: &str = "upload";
/// The engine writes the recording every 100 ms; wait this long before reading a finished run.
pub(super) const WRITER_SETTLE: Duration = Duration::from_millis(500);
/// How far ahead of the viewer's clock the file is fed. The viewer fast-forwards above 8 s of
/// buffered match and waits below 3 s, so this plays the replay at normal speed.
const FEED_AHEAD: Duration = Duration::from_secs(5);
const FEED_PERIOD: Duration = Duration::from_millis(500);
/// How long the viewer's engine may take to start playing before the feed clock starts anyway.
const VIEWER_BOOT: Duration = Duration::from_secs(30);

const RECORD_PORTS: u8 = 1;
const RECORD_SCORE: u8 = 2;
const RECORD_SYNC: u8 = 3;
const RECORD_END: u8 = 4;

fn folder() -> PathBuf {
    crate::pastas::dados().join("replays")
}

fn replay_file(run_id: &str) -> PathBuf {
    folder().join(format!("{run_id}.{REPLAY_EXTENSION}"))
}

fn marker_file(run_id: &str) -> PathBuf {
    folder().join(format!("{run_id}.{UPLOAD_MARKER}"))
}

/// Run ids become file names and URL segments.
fn is_valid_run_id(id: &str) -> bool {
    (1..=128).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// A finished recording and where it can be cut while being fed to a viewer.
struct Recording {
    bytes: Vec<u8>,
    header_len: usize,
    /// `(length of the file up to a sync record, frames complete there)`, in order.
    syncs: Vec<(usize, u32)>,
    frames: u32,
}

impl Recording {
    /// Reads a stream as written by the engine: a recording still open (the game is paused on the
    /// result screen) is closed after its last sync record.
    fn parse(stream: &[u8]) -> Option<Self> {
        let header_len = transmissao::header_size(stream).ok()??;
        let mut at = header_len;
        let mut syncs: Vec<(usize, u32)> = Vec::new();
        while at + 5 <= stream.len() {
            let frame = u32::from_le_bytes(stream[at + 1..at + 5].try_into().ok()?);
            let length = match stream[at] {
                RECORD_PORTS => match stream.get(at + 5) {
                    Some(&count) => 6 + usize::from(count) * 9,
                    None => break,
                },
                RECORD_SCORE => 13,
                RECORD_SYNC => 5,
                RECORD_END => 6,
                _ => break,
            };
            if at + length > stream.len() {
                break;
            }
            let kind = stream[at];
            at += length;
            if kind == RECORD_SYNC {
                syncs.push((at, frame));
            } else if kind == RECORD_END {
                return (frame > 0).then(|| Self { bytes: stream[..at].to_vec(), header_len, syncs, frames: frame });
            }
        }
        let &(length, frames) = syncs.last()?;
        if frames == 0 {
            return None;
        }
        let mut bytes = stream[..length].to_vec();
        bytes.push(RECORD_END);
        bytes.extend_from_slice(&frames.to_le_bytes());
        bytes.push(0); // reason: the game closed
        Some(Self { bytes, header_len, syncs, frames })
    }

    /// Frames per second of the recorded game.
    fn frame_rate(&self) -> f64 {
        let attoseconds = self.bytes.get(32..40).and_then(|b| b.try_into().ok()).map_or(0, u64::from_le_bytes);
        if attoseconds == 0 {
            60.0
        } else {
            1e18 / attoseconds as f64
        }
    }

    /// Length of the file that holds the match up to `elapsed` of play.
    fn length_at(&self, elapsed: Duration) -> usize {
        let frame = (elapsed.as_secs_f64() * self.frame_rate()) as u64;
        if frame >= u64::from(self.frames) {
            return self.bytes.len();
        }
        let before = self.syncs.partition_point(|&(_, complete)| u64::from(complete) <= frame);
        before.checked_sub(1).map_or(self.header_len, |i| self.syncs[i].0)
    }
}

/// A recording still open (the game is paused on the result) closed after its last complete moment,
/// as a viewer needs it.
pub(super) fn closed_stream(stream: &[u8]) -> Option<Vec<u8>> {
    Recording::parse(stream).map(|recording| recording.bytes)
}

/// Keeps the recording of match `match_id` as the replay of run `run_id`. Runs without a recording
/// (an engine that does not record, a Steam game) are left alone.
pub async fn keep(match_id: u32, run_id: &str) {
    if !is_valid_run_id(run_id) {
        return;
    }
    let Some(source) = transmissao::recording_of(match_id) else {
        log::info!("replay: no recording for run {run_id}");
        return;
    };
    tokio::time::sleep(WRITER_SETTLE).await;
    let recording = match std::fs::read(&source) {
        Ok(stream) => Recording::parse(&stream),
        Err(e) => {
            log::warn!("replay: could not read the recording of run {run_id} ({}): {e}", source.display());
            return;
        }
    };
    let Some(recording) = recording else {
        log::warn!("replay: the recording of run {run_id} holds no match");
        return;
    };
    let target = replay_file(run_id);
    let temporary = target.with_extension("tmp");
    let saved = std::fs::create_dir_all(folder())
        .and_then(|_| std::fs::write(&temporary, &recording.bytes))
        .and_then(|_| std::fs::rename(&temporary, &target));
    match saved {
        Ok(()) => log::info!("replay: run {run_id} kept ({} frames, {} bytes)", recording.frames, recording.bytes.len()),
        Err(e) => log::warn!("replay: could not save the replay of run {run_id}: {e}"),
    }
}

/// Run `run_id` is on the online ranking: queues its replay, if there is one, and sends what waits.
pub fn publish(app: &AppHandle, run_id: &str) {
    if !is_valid_run_id(run_id) || !replay_file(run_id).is_file() {
        return;
    }
    if let Err(e) = std::fs::write(marker_file(run_id), []) {
        log::warn!("replay: could not queue the replay of run {run_id}: {e}");
        return;
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move { send_pending(&app).await });
}

/// Sends the queued replays. One that fails for a passing reason stays queued for the next call.
pub async fn send_pending(app: &AppHandle) {
    static SENDING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let _sending = SENDING.lock().await;
    let Ok(entries) = std::fs::read_dir(folder()) else { return };
    let queued: Vec<String> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|e| e == UPLOAD_MARKER))
        .filter_map(|path| path.file_stem().and_then(|stem| stem.to_str()).map(str::to_string))
        .filter(|run_id| is_valid_run_id(run_id))
        .collect();
    if queued.is_empty() {
        return;
    }
    let Some(token) = app.state::<crate::session::SessionState>().snapshot().token else { return };
    for run_id in queued {
        let Ok(bytes) = std::fs::read(replay_file(&run_id)) else {
            let _ = std::fs::remove_file(marker_file(&run_id));
            continue;
        };
        match backend::upload_replay(&token, &run_id, bytes).await {
            Ok(()) => log::info!("replay: run {run_id} sent"),
            Err(ReplayUploadError::Rejected(e)) => log::warn!("replay: the server refused the replay of run {run_id}: {e}"),
            Err(ReplayUploadError::Later(e)) => {
                log::info!("replay: run {run_id} not sent yet ({e})");
                continue;
            }
        }
        let _ = std::fs::remove_file(marker_file(&run_id));
    }
}

/// Runs whose replay is on this PC.
#[tauri::command]
pub fn replay_list() -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(folder()) else { return Vec::new() };
    entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|e| e == REPLAY_EXTENSION))
        .filter_map(|path| path.file_stem().and_then(|stem| stem.to_str()).map(str::to_string))
        .collect()
}

/// The replay of `run_id`: this PC's copy, or the one on the backend.
async fn replay_of(run_id: &str) -> Result<Recording, String> {
    let stream = match std::fs::read(replay_file(run_id)) {
        Ok(stream) => stream,
        Err(_) => match backend::download_replay(run_id).await {
            Ok(Some(stream)) => stream,
            Ok(None) => return Err("REPLAY_UNAVAILABLE".into()),
            Err(e) => {
                log::warn!("replay: could not download run {run_id}: {e}");
                return Err("ASSISTIR_SEM_CONEXAO".into());
            }
        },
    };
    Recording::parse(&stream).ok_or_else(|| {
        log::warn!("replay: the recording of run {run_id} is not readable");
        "REPLAY_UNAVAILABLE".into()
    })
}

/// Opens the engine as a viewer of the replay of `run_id`, in a window, and returns its process (its
/// `transmissao://evento` events belong to this replay). Errors for the interface:
/// `REPLAY_UNAVAILABLE`, `ASSISTIR_SEM_CONEXAO`, `ASSISTIR_SEM_ROM:<rom>`, or the emulator's message.
#[tauri::command]
pub async fn replay_watch(app: AppHandle, run_id: String, roms: Vec<String>, motor_video: Option<super::emulador::VideoDoMotor>) -> Result<u32, String> {
    if !is_valid_run_id(&run_id) {
        return Err("REPLAY_UNAVAILABLE".into());
    }
    let recording = replay_of(&run_id).await?;
    // The replayed game must be one of this room's ROMs.
    let rom = transmissao::stream_rom(&recording.bytes)
        .filter(|rom| roms.iter().any(|r| r.trim().eq_ignore_ascii_case(rom)))
        .ok_or("REPLAY_UNAVAILABLE")?;
    transmissao::stop_watching();
    let initial = recording.length_at(FEED_AHEAD);
    let viewer = transmissao::open_viewer(&app, &rom, &recording.bytes[..initial], motor_video).await?;
    let pid = viewer.pid;
    log::info!("replay: run {run_id} ({rom}) in engine {pid}");
    tauri::async_runtime::spawn(feed(recording, initial, viewer));
    Ok(pid)
}

/// Appends the rest of the replay to the viewer's file at the pace of the match.
async fn feed(recording: Recording, mut written: usize, viewer: Viewer) {
    let Viewer { pid, mut file, stop, folder } = viewer;
    let watching = || !stop.load(Ordering::Relaxed) && super::detector::processo_vivo(pid);
    let opened = Instant::now();
    while watching() && !transmissao::is_playing(pid) && opened.elapsed() < VIEWER_BOOT {
        tokio::time::sleep(FEED_PERIOD).await;
    }
    let started = Instant::now();
    while watching() && written < recording.bytes.len() {
        tokio::time::sleep(FEED_PERIOD).await;
        let length = recording.length_at(started.elapsed() + FEED_AHEAD);
        if length > written {
            if file.write_all(&recording.bytes[written..length]).and_then(|_| file.flush()).is_err() {
                log::warn!("replay: could not write the viewer's file");
                break;
            }
            written = length;
        }
    }
    drop(file);
    transmissao::close_with_engine(pid, folder).await;
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A stream at 50 frames per second: one sync per second of match.
    fn stream(seconds: u32, end: bool) -> Vec<u8> {
        let mut bytes = b"SXBR".to_vec();
        bytes.extend_from_slice(&1u16.to_le_bytes());
        bytes.extend_from_slice(&66u16.to_le_bytes());
        bytes.resize(32, 0);
        bytes.extend_from_slice(&20_000_000_000_000_000u64.to_le_bytes());
        bytes.resize(66, 0);
        bytes.extend_from_slice(&[RECORD_PORTS, 0, 0, 0, 0, 1, 0, 7, 0, 0, 0, 7, 0, 0, 0]);
        for second in 1..=seconds {
            bytes.push(RECORD_SYNC);
            bytes.extend_from_slice(&(second * 50).to_le_bytes());
        }
        if end {
            bytes.push(RECORD_END);
            bytes.extend_from_slice(&(seconds * 50).to_le_bytes());
            bytes.push(0);
        }
        bytes
    }

    #[test]
    fn keeps_a_closed_recording_as_it_is() {
        let closed = stream(3, true);
        let recording = Recording::parse(&closed).unwrap();
        assert_eq!((recording.bytes, recording.frames), (closed, 150));
    }

    #[test]
    fn closes_an_open_recording_after_its_last_sync() {
        let mut open = stream(3, false);
        open.extend_from_slice(&[RECORD_SCORE, 150, 0]); // half written
        let recording = Recording::parse(&open).unwrap();
        assert_eq!(recording.bytes, stream(3, true));
        assert!(Recording::parse(&stream(0, false)).is_none());
        assert!(Recording::parse(b"not a recording").is_none());
    }

    #[test]
    fn feeds_the_match_in_play_order() {
        let recording = Recording::parse(&stream(10, true)).unwrap();
        assert!((recording.frame_rate() - 50.0).abs() < 1e-9);
        assert_eq!(recording.length_at(Duration::ZERO), 66);
        assert_eq!(recording.length_at(Duration::from_secs(5)), 66 + 15 + 5 * 5);
        assert_eq!(recording.length_at(Duration::from_secs(10)), recording.bytes.len());
    }

    /// The feed against this PC's engine: a replay plays at match speed, with no fast-forward and no
    /// waiting once it started. `SHMUPX_TEST_ENGINE=<engine folder> SHMUPX_TEST_ROMS=<ROM folder>
    /// SHMUPX_TEST_STREAM=<stream.bin of a ranked match at least 60 s long>`.
    #[test]
    #[ignore = "opens this PC's ShmupX Emulator"]
    fn replay_plays_at_match_speed() {
        use std::io::BufRead;
        use std::process::{Command, Stdio};
        use std::sync::atomic::AtomicBool;
        use std::sync::{Arc, Mutex};

        let engine = PathBuf::from(std::env::var("SHMUPX_TEST_ENGINE").expect("SHMUPX_TEST_ENGINE"));
        let roms = std::env::var("SHMUPX_TEST_ROMS").expect("SHMUPX_TEST_ROMS");
        let source = std::env::var("SHMUPX_TEST_STREAM").expect("SHMUPX_TEST_STREAM");
        let recording = Recording::parse(&std::fs::read(source).unwrap()).expect("recording");
        let rom = transmissao::stream_rom(&recording.bytes).expect("rom");
        let work = std::env::temp_dir().join("shmupx-replay-test");
        let _ = std::fs::remove_dir_all(&work);
        let folder = work.join("in");
        std::fs::create_dir_all(&folder).unwrap();
        let initial = recording.length_at(FEED_AHEAD);
        let mut file = std::fs::File::create(folder.join("stream.bin")).unwrap();
        file.write_all(&recording.bytes[..initial]).unwrap();
        let data = work.to_string_lossy().into_owned();
        let mut viewer = Command::new(engine.join("shmupx-engine.exe"))
            .args([&rom, "-rompath", &roms, "-cfg_directory", &data, "-nvram_directory", &data, "-inipath", &data])
            .args(["-skip_gameinfo", "-window", "-plugin", "shmupx", "-video", "none", "-sound", "none"])
            .arg(format!("-{}", transmissao::OPCAO_ASSISTIR))
            .arg(&folder)
            .current_dir(&engine)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("viewer's engine");
        let pid = viewer.id();
        let started = Instant::now();
        let events: Arc<Mutex<Vec<(f32, String)>>> = Default::default();
        let output = std::io::BufReader::new(viewer.stdout.take().unwrap());
        let sink = events.clone();
        let reader = std::thread::spawn(move || {
            for line in output.lines().map_while(Result::ok).filter(|l| l.starts_with("SHMUPX_BROADCAST ")) {
                transmissao::repassar_evento(pid, &line);
                sink.lock().unwrap().push((started.elapsed().as_secs_f32(), line));
            }
        });
        let stop = Arc::new(AtomicBool::new(false));
        tokio::runtime::Runtime::new().unwrap().block_on(async {
            let task = tokio::spawn(feed(recording, initial, Viewer { pid, file, stop: stop.clone(), folder }));
            tokio::time::sleep(Duration::from_secs(45)).await;
            stop.store(true, Ordering::Relaxed);
            let _ = viewer.kill();
            let _ = viewer.wait();
            task.await.unwrap();
        });
        reader.join().unwrap();
        let events = events.lock().unwrap();
        for (at, line) in events.iter() {
            println!("{at:5.1}s {line}");
        }
        let live = events.iter().position(|(_, l)| l.contains("\"live\"")).expect("the replay started playing");
        assert!(events[live..].iter().all(|(_, l)| !l.contains("catching_up") && !l.contains("buffering") && !l.contains("desync")));
    }

    #[test]
    fn run_ids_cannot_leave_the_folder() {
        assert!(is_valid_run_id("1f98cfc6-1b29-4ede-8885-ac94af2ee71d") && is_valid_run_id("offline-a_B9"));
        assert!(!is_valid_run_id("..") && !is_valid_run_id("a/b") && !is_valid_run_id(""));
    }
}
