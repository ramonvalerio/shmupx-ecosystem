//! Replays of ranked runs: the controls recording of a match (`SXBR`, see
//! shmupx-engine/docs/BROADCAST.md), kept as proof of the run and played back by other players'
//! engines. One per gameplay (`replays/{run_id}`), written once by its owner shortly after the result,
//! and removed with the gameplay when it stops being a record.

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use chrono::{Duration, Utc};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::error::AppError;
use crate::firestore::valor::{data, inteiro, ler_data, ler_mapa, ler_texto, mapa, texto};
use crate::firestore::Firestore;
use crate::services::gameplays::{atualizar, campos, criar, id_valido};

/// A Firestore document holds 1 MiB; a recording grows about 100 bytes per second of match.
pub const MAX_BYTES: usize = 900_000;
/// A recording is accepted only this long after the result, so it cannot be produced at leisure.
const UPLOAD_WINDOW_HOURS: i64 = 24;
const FIXED_HEADER_BYTES: usize = 64;

/// A well formed stream of the supported version, with at least one frame, closed by its end record.
pub fn is_finished_recording(bytes: &[u8]) -> bool {
    if bytes.len() <= FIXED_HEADER_BYTES || &bytes[..4] != b"SXBR" || u16::from_le_bytes([bytes[4], bytes[5]]) != 1 {
        return false;
    }
    let mut at = usize::from(u16::from_le_bytes([bytes[6], bytes[7]]));
    if at <= FIXED_HEADER_BYTES {
        return false;
    }
    while at + 5 <= bytes.len() {
        let length = match bytes[at] {
            1 => match bytes.get(at + 5) {
                Some(&count) => 6 + usize::from(count) * 9,
                None => return false,
            },
            2 => 13,
            3 => 5,
            4 => {
                let frames = u32::from_le_bytes([bytes[at + 1], bytes[at + 2], bytes[at + 3], bytes[at + 4]]);
                return at + 6 == bytes.len() && frames > 0;
            }
            _ => return false,
        };
        at += length;
    }
    false
}

/// Stores the recording of run `run_id` of player `uid` and returns the run's game. Sending the same
/// bytes again is accepted; a different recording for a run that has one is refused.
pub async fn store(fs: &Firestore, uid: &str, run_id: &str, bytes: &[u8]) -> Result<String, AppError> {
    if !id_valido(run_id) {
        return Err(AppError::bad_request("invalid run id"));
    }
    if bytes.len() > MAX_BYTES || !is_finished_recording(bytes) {
        return Err(AppError::bad_request("invalid or oversized recording"));
    }
    let transaction = fs.iniciar_transacao().await?;
    let outcome = store_in_transaction(fs, &transaction, uid, run_id, bytes).await;
    if !matches!(outcome, Ok((_, true))) {
        fs.desfazer(&transaction).await;
    }
    outcome.map(|(game, _)| game)
}

/// `(game, committed)`.
async fn store_in_transaction(fs: &Firestore, transaction: &str, uid: &str, run_id: &str, bytes: &[u8]) -> Result<(String, bool), AppError> {
    let path = format!("gameplays/{run_id}");
    // Someone else's run answers like a missing one, so ids are not confirmed.
    let gameplay = fs
        .ler(&path, transaction)
        .await?
        .filter(|g| ler_texto(g, "ownerId").as_deref() == Some(uid))
        .ok_or_else(|| AppError::not_found("run not found"))?;
    if !matches!(ler_texto(&gameplay, "status").as_deref(), Some("needs_review" | "approved")) {
        return Err(AppError::conflict("the run has no result"));
    }
    let game = ler_texto(&gameplay, "gameId").unwrap_or_default();
    let digest: String = Sha256::digest(bytes).iter().map(|byte| format!("{byte:02x}")).collect();
    if let Some(existing) = ler_mapa(&gameplay, "replay") {
        if ler_texto(&existing, "sha256").as_deref() == Some(digest.as_str()) {
            return Ok((game, false));
        }
        return Err(AppError::conflict("the run already has a recording"));
    }
    let now = Utc::now();
    let submitted = ler_mapa(&gameplay, "result").and_then(|result| ler_data(&result, "submittedAt"));
    if submitted.is_none_or(|at| now - at > Duration::hours(UPLOAD_WINDOW_HOURS)) {
        return Err(AppError::conflict("the time to send the recording of this run is over"));
    }
    let blob: Value = json!({ "bytesValue": STANDARD.encode(bytes) });
    let replay = criar(fs, &format!("replays/{run_id}"), campos(&[
        ("ownerId", texto(uid)),
        ("gameId", texto(&game)),
        ("sha256", texto(&digest)),
        ("createdAt", data(now)),
        ("data", blob),
    ]));
    let mark = atualizar(
        fs,
        &path,
        campos(&[("replay", mapa(campos(&[("sha256", texto(&digest)), ("size", inteiro(bytes.len() as i64)), ("uploadedAt", data(now))])))]),
        Some(&["replay"]),
    );
    fs.confirmar(transaction, vec![replay, mark]).await?;
    Ok((game, true))
}

/// The recording of run `run_id`, if it has one.
pub async fn load(fs: &Firestore, run_id: &str) -> Result<Option<Vec<u8>>, AppError> {
    if !id_valido(run_id) {
        return Ok(None);
    }
    let Some(document) = fs.ler_documento(&format!("replays/{run_id}")).await? else { return Ok(None) };
    let encoded = document.get("data").and_then(|value| value.get("bytesValue")).and_then(Value::as_str);
    Ok(encoded.and_then(|text| STANDARD.decode(text).ok()))
}

/// Removes the recording of a gameplay that left the database (no-op without one).
pub async fn remove(fs: &Firestore, run_id: &str) -> Result<(), AppError> {
    fs.apagar(&format!("replays/{run_id}")).await
}

#[cfg(test)]
mod tests {
    use super::is_finished_recording;

    fn stream(records: &[u8]) -> Vec<u8> {
        let mut bytes = b"SXBR".to_vec();
        bytes.extend_from_slice(&1u16.to_le_bytes());
        bytes.extend_from_slice(&66u16.to_le_bytes());
        bytes.resize(66, 0);
        bytes.extend_from_slice(records);
        bytes
    }

    #[test]
    fn accepts_only_finished_recordings() {
        let sync = [3, 9, 0, 0, 0];
        let end = [4, 9, 0, 0, 0, 0];
        let ports = [1, 0, 0, 0, 0, 1, 0, 7, 0, 0, 0, 7, 0, 0, 0];
        assert!(is_finished_recording(&stream(&[&ports[..], &sync, &end].concat())));
        assert!(!is_finished_recording(&stream(&sync)), "no end record");
        assert!(!is_finished_recording(&stream(&[&end[..], &sync].concat())), "data after the end");
        assert!(!is_finished_recording(&stream(&[4, 0, 0, 0, 0, 0])), "no frame");
        assert!(!is_finished_recording(&stream(&[9, 0, 0, 0, 0, 0])), "unknown record");
        assert!(!is_finished_recording(b"not a recording"));
    }

    #[tokio::test]
    #[ignore = "needs the Firestore emulator"]
    async fn stores_one_recording_per_run_in_the_emulator() {
        use super::{load, remove, store};
        use crate::firestore::valor::{data, inteiro, mapa, texto};
        use crate::firestore::Firestore;
        use crate::services::gameplays::campos;
        use chrono::{Duration, Utc};

        assert!(std::env::var("FIRESTORE_EMULATOR_HOST").is_ok(), "this test only runs against the emulator");
        // SAFETY: isolated --ignored test; no other thread reads these variables now.
        unsafe { std::env::set_var("FIREBASE_PROJECT_ID", "demo-shmupx") };
        let fs = Firestore::do_ambiente().unwrap();
        let suffix = uuid::Uuid::new_v4().simple().to_string();
        let (uid, run, old_run) = (format!("uid-{suffix}"), format!("run-{suffix}"), format!("old-{suffix}"));
        for (id, submitted) in [(&run, Utc::now()), (&old_run, Utc::now() - Duration::hours(25))] {
            let gameplay = campos(&[
                ("ownerId", texto(&uid)),
                ("gameId", texto("aero-fighters-2")),
                ("status", texto("needs_review")),
                ("result", mapa(campos(&[("score", inteiro(10)), ("submittedAt", data(submitted))]))),
            ]);
            fs.gravar(&format!("gameplays/{id}"), gameplay, &["ownerId", "gameId", "status", "result"]).await.unwrap();
        }
        let recording = stream(&[3, 9, 0, 0, 0, 4, 9, 0, 0, 0, 0]);

        assert!(store(&fs, "someone-else", &run, &recording).await.is_err());
        assert!(store(&fs, &uid, &old_run, &recording).await.is_err(), "too late");
        assert_eq!(store(&fs, &uid, &run, &recording).await.unwrap(), "aero-fighters-2");
        assert_eq!(load(&fs, &run).await.unwrap().as_deref(), Some(recording.as_slice()));
        assert!(store(&fs, &uid, &run, &recording).await.is_ok(), "a resend is accepted");
        let other = stream(&[3, 8, 0, 0, 0, 4, 8, 0, 0, 0, 0]);
        assert!(store(&fs, &uid, &run, &other).await.is_err(), "a recording is never replaced");
        // The gameplay keeps its other fields.
        let gameplay = fs.ler_documento(&format!("gameplays/{run}")).await.unwrap().unwrap();
        assert!(gameplay.contains_key("result") && gameplay.contains_key("replay"));
        remove(&fs, &run).await.unwrap();
        assert_eq!(load(&fs, &run).await.unwrap(), None);
    }
}
