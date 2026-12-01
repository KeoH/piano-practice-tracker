//! Tauri IPC commands (the contract in section 5 of the specification).
//!
//! They are all `async` so they don't block the UI's main thread; the modules they wrap are
//! synchronous and fast, except MIDI analysis/slicing.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};

use base64::Engine as _;
use tauri::{AppHandle, Emitter, Manager, Runtime, State};

use crate::audio_engine::{self, AudioEngine};
use crate::challenge::{self, ChallengeEmitter, ChallengeRunner};
use crate::composition::{self, MixMode};
use crate::i18n;
use crate::midi_notes;
use crate::midi_recorder::{self, MidiRecorder, MidiSink};
use crate::midi_slicer;
use crate::models::*;
use crate::paths::AppDirs;
use crate::raw_history::{remove_file_quietly, TrimAction};
use crate::score;
use crate::soundfont;
use crate::starter_melodies;
use crate::db::ScoreFragment;
use crate::vault::{self, AppConfig, OpenOutcome, Vault};
use crate::wav::WavWriter;

/// Maximum number of activity blocks returned to the frontend.
const ACTIVITY_BLOCKS: usize = 200;
/// Cut suggestions: silence that separates two passages, and the shortest passage kept apart.
const DEFAULT_SEGMENT_GAP_MS: u64 = 3_000;
const MIN_SEGMENT_MS: u64 = 4_000;

pub struct AppState {
    /// App directories outside the vault (configuration and built-in SoundFont).
    pub dirs: AppDirs,
    pub config: Mutex<AppConfig>,
    /// Open vault. `None` until the user creates or opens one.
    pub vault: RwLock<Option<Arc<Vault>>>,
    pub recorder: MidiRecorder,
    pub audio: Arc<AudioEngine>,
    /// Session being recorded right now (if any).
    pub recording_session: Mutex<Option<String>>,
    pub soundfont: Arc<Mutex<SoundfontState>>,
    /// Challenge in progress (if any). It uses `recorder` for the capture.
    pub challenge: Mutex<Option<ActiveChallenge>>,
}

/// Active SoundFont and whether a background load is in progress.
pub struct SoundfontState {
    pub current: PathBuf,
    pub loading: bool,
}

/// Loads `path` into the engine on a separate thread; when done it updates the shared state.
/// If it fails, the previous SoundFont is kept.
pub fn load_soundfont_in_background(audio: Arc<AudioEngine>, state: Arc<Mutex<SoundfontState>>, path: PathBuf) {
    let previous = {
        let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
        s.loading = true;
        std::mem::replace(&mut s.current, path.clone())
    };
    std::thread::spawn(move || {
        let result = audio.load_soundfont(&path);
        let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
        s.loading = false;
        if let Err(e) = result {
            log::error!("{e}");
            s.current = previous;
        }
    });
}

impl AppState {
    /// Open vault, or an error if there is none.
    pub fn vault(&self) -> Result<Arc<Vault>, String> {
        self.vault
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
            .ok_or_else(|| t!("backend.noVault"))
    }

    fn current_vault(&self) -> Option<Arc<Vault>> {
        self.vault.read().unwrap_or_else(|p| p.into_inner()).clone()
    }

    fn vault_info(&self) -> VaultInfo {
        let config = self.config.lock().unwrap_or_else(|p| p.into_inner());
        vault::vault_info(&config, self.current_vault().as_deref(), &self.dirs)
    }

    /// Saves the machine configuration; a failure is only logged.
    fn save_config(&self, config: &AppConfig) {
        if let Err(e) = config.save(&self.dirs.config_file) {
            log::error!("{e}");
        }
    }

    /// Releases the open vault (lock included). Fails if a recording is in progress.
    pub fn close_vault(&self) -> Result<(), String> {
        if self.recorder.is_recording() {
            return Err(t!("backend.stopRecordingToSwitchVault"));
        }
        let _ = self.audio.stop();
        let old = self.vault.write().unwrap_or_else(|p| p.into_inner()).take();
        if let Some(old) = old {
            // Even if a command still uses it, the lock is released right away.
            old.release_lock();
        }
        Ok(())
    }

    fn recording_session(&self) -> Option<String> {
        self.recording_session.lock().ok().and_then(|g| g.clone())
    }

    fn set_recording_session(&self, value: Option<String>) {
        if let Ok(mut g) = self.recording_session.lock() {
            *g = value;
        }
    }

    fn ensure_not_recording(&self, session_id: &str) -> Result<(), String> {
        if self.recording_session().as_deref() == Some(session_id) {
            return Err(t!("backend.sessionIsRecording"));
        }
        Ok(())
    }

    fn raw_path_of(&self, session: &SessionDto) -> Result<PathBuf, String> {
        session
            .raw_midi_path
            .as_ref()
            .map(PathBuf::from)
            .filter(|p| p.exists())
            .ok_or_else(|| t!("backend.noRawTrack"))
    }
}

// ---------------------------------------------------------------------------
// MIDI devices and recording
// ---------------------------------------------------------------------------

#[tauri::command]
pub async fn list_midi_ports() -> Result<Vec<MidiPortInfo>, String> {
    Ok(midi_recorder::list_ports())
}

#[tauri::command]
pub async fn start_recording(
    state: State<'_, AppState>,
    session_id: String,
    port_id: String,
    bpm: u32,
    metronome_on: bool,
    live_synth_on: bool,
) -> Result<(), String> {
    let vault = state.vault()?;
    if state.recorder.is_recording() {
        return Err(t!("backend.recorder.alreadyRunning"));
    }
    let session = vault.db.get_session(&session_id)?;
    let bpm = bpm.clamp(40, 240);
    // An existing raw take is resumed, accumulating its duration.
    let resume_from = session.raw_midi_path.as_ref().map(PathBuf::from).filter(|p| p.exists());

    state.audio.stop()?;
    state.audio.set_live_synth(live_synth_on);
    state.audio.set_metronome(metronome_on, bpm);

    let audio = state.audio.clone();
    let sink: MidiSink = Arc::new(move |bytes: &[u8]| audio.send_live_midi(bytes));
    if let Err(e) = state.recorder.start(&port_id, bpm, resume_from.as_deref(), sink) {
        state.audio.set_metronome(false, bpm);
        state.audio.set_live_synth(false);
        return Err(e);
    }
    state.set_recording_session(Some(session_id));
    Ok(())
}

#[tauri::command]
pub async fn update_live_recording_settings(
    state: State<'_, AppState>,
    bpm: u32,
    metronome_on: bool,
    live_synth_on: bool,
) -> Result<(), String> {
    let bpm = bpm.clamp(40, 240);
    state.audio.set_metronome(metronome_on, bpm);
    state.audio.set_live_synth(live_synth_on);
    if state.recorder.is_recording() {
        state.recorder.set_bpm(bpm);
    }
    Ok(())
}

#[tauri::command]
pub async fn stop_recording(state: State<'_, AppState>, session_id: String) -> Result<SessionDto, String> {
    let vault = state.vault()?;
    if !state.recorder.is_recording() || state.challenge_melody_id().is_some() {
        return Err(t!("backend.recorder.notRunning"));
    }
    if let Some(active) = state.recording_session() {
        if active != session_id {
            return Err(t!("backend.recorder.otherSession"));
        }
    }
    let output = vault.paths.raw_session_file(&session_id);
    let result = state.recorder.stop(&output);
    state.set_recording_session(None);
    state.audio.set_metronome(false, 120);
    state.audio.set_live_synth(false);

    let duration_ms = result?;
    // A resumed recording is appended: only the new part counts as practice.
    let previous_ms = vault.db.get_session(&session_id).map(|s| s.raw_duration_ms).unwrap_or(0);
    let session = vault.db.set_session_raw_midi(&session_id, &output.to_string_lossy(), duration_ms)?;
    if let Err(e) = vault.db.add_practice_entry(&session_id, duration_ms.saturating_sub(previous_ms)) {
        log::error!("Could not record the practice time: {e}");
    }
    // The snapshots don't contain what was just recorded: undoing would lose it.
    if let Err(e) = vault.clear_raw_history(&session_id) {
        log::error!("{e}");
    }
    Ok(session)
}

// ---------------------------------------------------------------------------
// Slicing and playback
// ---------------------------------------------------------------------------

#[tauri::command]
pub async fn get_midi_activity(file_path: String) -> Result<MidiActivityDto, String> {
    tauri::async_runtime::spawn_blocking(move || {
        midi_slicer::analyze_midi_activity(Path::new(&file_path), ACTIVITY_BLOCKS)
    })
    .await
    .map_err(|e| t!("backend.internal", e = e))?
}

/// Notes and pedal of a `.mid` file, for the piano roll.
#[tauri::command]
pub async fn get_midi_notes(file_path: String) -> Result<MidiNotesDto, String> {
    tauri::async_runtime::spawn_blocking(move || midi_notes::extract_notes(Path::new(&file_path)))
        .await
        .map_err(|e| t!("backend.internal", e = e))?
}

#[tauri::command]
pub async fn extract_midi_fragment(
    state: State<'_, AppState>,
    req: ExtractFragmentReq,
) -> Result<FragmentCreatedResponse, String> {
    let vault = state.vault()?;
    state.ensure_not_recording(&req.session_id)?;
    if req.end_ms <= req.start_ms {
        return Err(t!("backend.rangeEndBeforeStart"));
    }
    let session = vault.db.get_session(&req.session_id)?;
    let raw = state.raw_path_of(&session)?;
    let session_duration_before = session.raw_duration_ms;
    // The player could be reading the raw take we are about to rewrite.
    state.audio.stop()?;

    let fragment_id = uuid::Uuid::new_v4().to_string();
    let dest = vault.paths.fragment_file(&fragment_id);
    let snapshot = vault.snapshot_raw(&req.session_id, &raw)?;
    let slice = {
        let (raw, dest) = (raw.clone(), dest.clone());
        let (start, end, bpm) = (req.start_ms, req.end_ms, session.bpm);
        tauri::async_runtime::spawn_blocking(move || midi_slicer::extract_fragment_and_trim(&raw, start, end, &dest, bpm))
            .await
            .map_err(|e| t!("backend.internal", e = e))
            .and_then(|r| r)
    };
    let slice = match slice {
        Ok(s) => s,
        Err(e) => {
            // The raw take is rewritten last, so a failure leaves it untouched.
            remove_file_quietly(&snapshot);
            return Err(e);
        }
    };

    let title = if req.title.trim().is_empty() { t!("backend.defaults.fragmentTitle") } else { req.title.trim().to_string() };
    let fragment = match vault.db.insert_fragment(
        &fragment_id,
        &req.session_id,
        &title,
        req.explanation.trim(),
        &dest.to_string_lossy(),
        session.bpm,
        slice.fragment_duration_ms,
    ) {
        Ok(f) => f,
        Err(e) => {
            // Without the fragment the section would be lost: the raw take goes back as it was.
            remove_file_quietly(&dest);
            vault.restore_snapshot(&snapshot, &raw);
            return Err(e);
        }
    };
    let fragment = match req.piece_id.as_deref().filter(|p| !p.is_empty()) {
        Some(piece_id) => vault.db.set_fragment_piece(&fragment.id, Some(piece_id), &req.passage).unwrap_or_else(|e| {
            log::error!("{e}");
            fragment
        }),
        None => fragment,
    };
    let session = vault
        .db
        .set_session_raw_midi(&req.session_id, &raw.to_string_lossy(), slice.remaining_duration_ms)?;
    vault.record_trim(&req.session_id, &snapshot, session_duration_before, TrimAction::Extract, Some(&fragment.id));
    Ok(FragmentCreatedResponse { fragment, session })
}

#[tauri::command]
pub async fn discard_midi_range(
    state: State<'_, AppState>,
    session_id: String,
    start_ms: u64,
    end_ms: u64,
) -> Result<SessionDto, String> {
    if end_ms <= start_ms {
        return Err(t!("backend.rangeEndBeforeStart"));
    }
    discard_from_raw(&state, &session_id, vec![(start_ms, end_ms)]).await
}

/// Discards several ranges of the raw take at once (e.g. every silence), as a single undo step.
#[tauri::command]
pub async fn discard_midi_ranges(
    state: State<'_, AppState>,
    session_id: String,
    ranges: Vec<TimeRangeDto>,
) -> Result<SessionDto, String> {
    if ranges.is_empty() || ranges.iter().any(|r| r.end_ms <= r.start_ms) {
        return Err(t!("backend.rangeEndBeforeStart"));
    }
    discard_from_raw(&state, &session_id, ranges.iter().map(|r| (r.start_ms, r.end_ms)).collect()).await
}

async fn discard_from_raw(state: &AppState, session_id: &str, ranges: Vec<(u64, u64)>) -> Result<SessionDto, String> {
    let vault = state.vault()?;
    state.ensure_not_recording(session_id)?;
    let session = vault.db.get_session(session_id)?;
    let raw = state.raw_path_of(&session)?;
    state.audio.stop()?;

    let snapshot = vault.snapshot_raw(session_id, &raw)?;
    let new_duration = {
        let (raw, bpm) = (raw.clone(), session.bpm);
        tauri::async_runtime::spawn_blocking(move || midi_slicer::discard_ranges(&raw, &ranges, bpm))
            .await
            .map_err(|e| t!("backend.internal", e = e))
            .and_then(|r| r)
    };
    let new_duration = match new_duration {
        Ok(d) => d,
        Err(e) => {
            remove_file_quietly(&snapshot);
            return Err(e);
        }
    };
    let updated = vault.db.set_session_raw_midi(session_id, &raw.to_string_lossy(), new_duration)?;
    vault.record_trim(session_id, &snapshot, session.raw_duration_ms, TrimAction::Discard, None);
    Ok(updated)
}

/// Passages of the take separated by at least `min_gap_ms` of silence (3 s by default).
#[tauri::command]
pub async fn suggest_midi_segments(file_path: String, min_gap_ms: Option<u64>) -> Result<Vec<TimeRangeDto>, String> {
    let min_gap = min_gap_ms.unwrap_or(DEFAULT_SEGMENT_GAP_MS).clamp(500, 60_000);
    tauri::async_runtime::spawn_blocking(move || {
        midi_notes::suggest_segments(Path::new(&file_path), min_gap, MIN_SEGMENT_MS)
    })
    .await
    .map_err(|e| t!("backend.internal", e = e))?
}

#[tauri::command]
pub async fn undo_raw_trim(state: State<'_, AppState>, session_id: String) -> Result<UndoTrimResult, String> {
    let vault = state.vault()?;
    state.ensure_not_recording(&session_id)?;
    state.audio.stop()?;
    vault.undo_trim(&session_id)
}

#[tauri::command]
pub async fn play_midi_file(state: State<'_, AppState>, file_path: String, start_ms: u64) -> Result<(), String> {
    state.audio.play_file(Path::new(&file_path), start_ms)
}

#[tauri::command]
pub async fn pause_midi_playback(state: State<'_, AppState>) -> Result<(), String> {
    state.audio.pause()
}

#[tauri::command]
pub async fn seek_midi_playback(state: State<'_, AppState>, ms: u64) -> Result<(), String> {
    state.audio.seek(ms)
}

#[tauri::command]
pub async fn stop_midi_playback(state: State<'_, AppState>) -> Result<(), String> {
    state.audio.stop()
}

/// Sample rate of the exported audio.
const EXPORT_SAMPLE_RATE: u32 = 44_100;
/// Nominal tempo of exported compositions: they are timed in seconds, not bars.
const EXPORT_MIDI_BPM: u32 = 120;

/// Renders a `.mid` file to a 16-bit stereo WAV with the current SoundFont. Returns the path
/// written (with a `.wav` extension added if it had none).
/// `dest_path` with the `ext` extension (added if it has another one or none).
fn with_extension(dest_path: String, ext: &str) -> PathBuf {
    let mut dest = PathBuf::from(dest_path);
    if !dest.extension().is_some_and(|e| e.eq_ignore_ascii_case(ext)) {
        dest.as_mut_os_string().push(format!(".{ext}"));
    }
    dest
}

#[tauri::command]
pub async fn export_audio(state: State<'_, AppState>, file_path: String, dest_path: String) -> Result<String, String> {
    let sound_font = state.audio.sound_font().ok_or_else(|| t!("backend.export.noSoundfont"))?;
    let dest = with_extension(dest_path, "wav");
    tauri::async_runtime::spawn_blocking(move || {
        let mut wav = WavWriter::create(&dest, EXPORT_SAMPLE_RATE, 2)?;
        audio_engine::render_file_offline(sound_font, Path::new(&file_path), EXPORT_SAMPLE_RATE, |b| wav.write(b))?;
        wav.finish(EXPORT_SAMPLE_RATE).map(|p| p.to_string_lossy().into_owned())
    })
    .await
    .map_err(|e| t!("backend.internal", e = e))?
}

/// Playback speed (1.0 = original tempo). Returns the speed applied after clamping.
#[tauri::command]
pub async fn set_playback_rate(state: State<'_, AppState>, rate: f32) -> Result<f32, String> {
    state.audio.set_playback_rate(rate);
    Ok(state.audio.playback_rate())
}

/// A-B loop of the loaded file; without `start_ms` / `end_ms` the loop is removed.
#[tauri::command]
pub async fn set_playback_loop(
    state: State<'_, AppState>,
    start_ms: Option<u64>,
    end_ms: Option<u64>,
) -> Result<(), String> {
    let range = start_ms.zip(end_ms);
    state.audio.set_playback_loop(range)
}

// ---------------------------------------------------------------------------
// Repertoire
// ---------------------------------------------------------------------------

#[tauri::command]
pub async fn get_pieces(state: State<'_, AppState>) -> Result<Vec<PieceSummaryDto>, String> {
    state.vault()?.db.list_pieces()
}

#[tauri::command]
pub async fn get_piece_detail(state: State<'_, AppState>, piece_id: String) -> Result<PieceDetailDto, String> {
    state.vault()?.db.get_piece_detail(&piece_id)
}

#[tauri::command]
pub async fn create_piece(state: State<'_, AppState>, title: String, composer: String) -> Result<PieceDto, String> {
    let title = if title.trim().is_empty() { t!("backend.defaults.pieceTitle") } else { title.trim().to_string() };
    state.vault()?.db.create_piece(&title, composer.trim())
}

#[tauri::command]
pub async fn update_piece(
    state: State<'_, AppState>,
    piece_id: String,
    title: String,
    composer: String,
    notes: String,
    archived: bool,
) -> Result<PieceDto, String> {
    let vault = state.vault()?;
    let title = if title.trim().is_empty() { t!("backend.defaults.pieceTitle") } else { title.trim().to_string() };
    vault.db.update_piece(&piece_id, &title, composer.trim(), &notes, archived)
}

/// Deletes the piece; its fragments stay in their sessions.
#[tauri::command]
pub async fn delete_piece(state: State<'_, AppState>, piece_id: String) -> Result<(), String> {
    state.vault()?.db.delete_piece(&piece_id)
}

/// Files a fragment under a piece and passage (`piece_id = None` takes it out).
#[tauri::command]
pub async fn assign_fragment_piece(
    state: State<'_, AppState>,
    fragment_id: String,
    piece_id: Option<String>,
    passage: String,
) -> Result<FragmentDto, String> {
    let piece_id = piece_id.filter(|p| !p.is_empty());
    let passage = if piece_id.is_some() { passage } else { String::new() };
    state.vault()?.db.set_fragment_piece(&fragment_id, piece_id.as_deref(), &passage)
}

/// Files a score of the staff editor under a piece (`piece_id = None` takes it out). It is a link of
/// its own: `save_score` never writes it.
#[tauri::command]
pub async fn assign_score_piece(
    state: State<'_, AppState>,
    score_id: String,
    piece_id: Option<String>,
) -> Result<ScoreSummaryDto, String> {
    let piece_id = piece_id.filter(|p| !p.is_empty());
    state.vault()?.db.set_score_piece(&score_id, piece_id.as_deref())
}

/// Sets the order of the scores of a piece (`score_ids` is all of them, first to last).
#[tauri::command]
pub async fn reorder_piece_scores(
    state: State<'_, AppState>,
    piece_id: String,
    score_ids: Vec<String>,
) -> Result<Vec<ScoreSummaryDto>, String> {
    state.vault()?.db.reorder_piece_scores(&piece_id, &score_ids)
}

#[tauri::command]
pub async fn get_collections(state: State<'_, AppState>) -> Result<Vec<CollectionDto>, String> {
    state.vault()?.db.list_collections()
}

#[tauri::command]
pub async fn create_collection(state: State<'_, AppState>, name: String) -> Result<CollectionDto, String> {
    let name = if name.trim().is_empty() { t!("backend.defaults.collectionName") } else { name.trim().to_string() };
    state.vault()?.db.create_collection(&name)
}

#[tauri::command]
pub async fn rename_collection(state: State<'_, AppState>, collection_id: String, name: String) -> Result<CollectionDto, String> {
    let name = if name.trim().is_empty() { t!("backend.defaults.collectionName") } else { name.trim().to_string() };
    state.vault()?.db.rename_collection(&collection_id, &name)
}

/// Deletes the collection; its pieces stay in the repertoire.
#[tauri::command]
pub async fn delete_collection(state: State<'_, AppState>, collection_id: String) -> Result<(), String> {
    state.vault()?.db.delete_collection(&collection_id)
}

/// Puts the piece in exactly these collections; resolves with every collection as stored.
#[tauri::command]
pub async fn set_piece_collections(
    state: State<'_, AppState>,
    piece_id: String,
    collection_ids: Vec<String>,
) -> Result<Vec<CollectionDto>, String> {
    state.vault()?.db.set_piece_collections(&piece_id, &collection_ids)
}

// ---------------------------------------------------------------------------
// Compositions
// ---------------------------------------------------------------------------

#[tauri::command]
pub async fn get_compositions(state: State<'_, AppState>) -> Result<Vec<CompositionSummaryDto>, String> {
    state.vault()?.db.list_compositions()
}

#[tauri::command]
pub async fn create_composition(state: State<'_, AppState>, title: String) -> Result<CompositionDto, String> {
    let title = if title.trim().is_empty() { t!("backend.defaults.compositionTitle") } else { title.trim().to_string() };
    state.vault()?.db.create_composition(&title, &t!("backend.defaults.trackName", n = 1))
}

#[tauri::command]
pub async fn get_composition(state: State<'_, AppState>, composition_id: String) -> Result<CompositionDto, String> {
    state.vault()?.db.get_composition(&composition_id)
}

/// Saves the whole document (title, tracks and clips) and returns it as stored. If the
/// composition is loaded in the player, it carries on playing the new version.
#[tauri::command]
pub async fn save_composition(state: State<'_, AppState>, composition: CompositionDto) -> Result<CompositionDto, String> {
    let mut doc = composition;
    if doc.title.trim().is_empty() {
        doc.title = t!("backend.defaults.compositionTitle");
    }
    let saved = state.vault()?.db.save_composition(&doc)?;
    let key = composition::playback_key(&saved.id);
    if state.audio.active_key().as_deref() == Some(key.as_str()) {
        let mix = composition::channel_mix(&composition::track_mix(&saved));
        let (events, duration_us) = composition_events(saved.clone(), MixMode::Live).await?;
        state.audio.set_channel_mix(&mix);
        state.audio.replace_sequence(&key, events, duration_us);
    }
    Ok(saved)
}

#[tauri::command]
pub async fn delete_composition(state: State<'_, AppState>, composition_id: String) -> Result<(), String> {
    if state.audio.active_key() == Some(composition::playback_key(&composition_id)) {
        state.audio.stop()?;
    }
    state.vault()?.db.delete_composition(&composition_id)
}

/// Mixdown of a composition on a blocking thread (it reads the fragments' MIDI).
async fn composition_events(doc: CompositionDto, mode: MixMode) -> Result<(Vec<midi_slicer::TimedMidiEvent>, u64), String> {
    tauri::async_runtime::spawn_blocking(move || composition::build_events(&doc, mode))
        .await
        .map_err(|e| t!("backend.internal", e = e))?
}

/// Plays the composition from `start_ms` in the global player; progress reports it as
/// `composition:<id>`. Pause, seek, loop and speed are the usual playback commands.
#[tauri::command]
pub async fn play_composition(state: State<'_, AppState>, composition_id: String, start_ms: u64) -> Result<(), String> {
    let doc = state.vault()?.db.get_composition(&composition_id)?;
    let key = composition::playback_key(&doc.id);
    let mix = composition::channel_mix(&composition::track_mix(&doc));
    let (events, duration_us) = composition_events(doc, MixMode::Live).await?;
    state.audio.set_channel_mix(&mix);
    state.audio.play_sequence(&key, events, duration_us, start_ms)
}

/// The composition to export, refusing an empty one.
fn exportable_composition(state: &AppState, composition_id: &str) -> Result<CompositionDto, String> {
    let doc = state.vault()?.db.get_composition(composition_id)?;
    if doc.tracks.iter().all(|t| t.clips.is_empty()) {
        return Err(t!("backend.export.emptyComposition"));
    }
    Ok(doc)
}

/// Renders the composition as heard (mute, solo and volume included) to a 16-bit stereo WAV.
/// Returns the path written.
#[tauri::command]
pub async fn export_composition_audio(state: State<'_, AppState>, composition_id: String, dest_path: String) -> Result<String, String> {
    let sound_font = state.audio.sound_font().ok_or_else(|| t!("backend.export.noSoundfont"))?;
    let doc = exportable_composition(&state, &composition_id)?;
    let dest = with_extension(dest_path, "wav");
    tauri::async_runtime::spawn_blocking(move || {
        let (events, duration_us) = composition::build_events(&doc, MixMode::Export)?;
        let mut wav = WavWriter::create(&dest, EXPORT_SAMPLE_RATE, 2)?;
        audio_engine::render_events_offline(sound_font, events, duration_us, EXPORT_SAMPLE_RATE, |b| wav.write(b))?;
        wav.finish(EXPORT_SAMPLE_RATE).map(|p| p.to_string_lossy().into_owned())
    })
    .await
    .map_err(|e| t!("backend.internal", e = e))?
}

/// Writes the composition as a MIDI file (format 1) with one named track per track that sounds,
/// its instrument and volume. Returns the path written.
#[tauri::command]
pub async fn export_composition_midi(state: State<'_, AppState>, composition_id: String, dest_path: String) -> Result<String, String> {
    let doc = exportable_composition(&state, &composition_id)?;
    let dest = with_extension(dest_path, "mid");
    let bpm = doc.bpm.unwrap_or(EXPORT_MIDI_BPM);
    tauri::async_runtime::spawn_blocking(move || {
        let (tracks, duration_us) = composition::build_named_tracks(&doc)?;
        midi_slicer::write_smf_multitrack(&dest, &tracks, bpm, duration_us)?;
        Ok(dest.to_string_lossy().into_owned())
    })
    .await
    .map_err(|e| t!("backend.internal", e = e))?
}

/// Writes a score's PDF to `dest_path` (a `.pdf` extension is added if it has none). The frontend draws the PDF,
/// since the layout of a score lives there, and sends the bytes in base64. Returns the path written.
#[tauri::command]
pub async fn export_score_pdf(dest_path: String, data_base64: String) -> Result<String, String> {
    let dest = with_extension(dest_path, "pdf");
    tauri::async_runtime::spawn_blocking(move || {
        let payload = data_base64.split_once(',').map(|(_, b)| b).unwrap_or(&data_base64);
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(payload.trim())
            .map_err(|_| t!("backend.export.pdfInvalid"))?;
        if !bytes.starts_with(b"%PDF-") {
            return Err(t!("backend.export.pdfInvalid"));
        }
        midi_slicer::atomic_write(&dest, &bytes)?;
        Ok(dest.to_string_lossy().into_owned())
    })
    .await
    .map_err(|e| t!("backend.internal", e = e))?
}

/// Renders a score as it is in the editor (saved or not) to a 16-bit stereo WAV: what `play_score` plays, at
/// the original tempo. Returns the path written (with a `.wav` extension added if it had none).
#[tauri::command]
pub async fn export_score_audio(state: State<'_, AppState>, score: ScoreDto, dest_path: String) -> Result<String, String> {
    let sound_font = state.audio.sound_font().ok_or_else(|| t!("backend.export.noSoundfont"))?;
    let dest = with_extension(dest_path, "wav");
    tauri::async_runtime::spawn_blocking(move || {
        let (events, duration_us) = score_playback(&score)?;
        let mut wav = WavWriter::create(&dest, EXPORT_SAMPLE_RATE, 2)?;
        audio_engine::render_events_offline(sound_font, events, duration_us, EXPORT_SAMPLE_RATE, |b| wav.write(b))?;
        wav.finish(EXPORT_SAMPLE_RATE).map(|p| p.to_string_lossy().into_owned())
    })
    .await
    .map_err(|e| t!("backend.internal", e = e))?
}

/// General MIDI programs the active SoundFont has (empty while none is loaded).
#[tauri::command]
pub async fn get_soundfont_programs(state: State<'_, AppState>) -> Result<Vec<u8>, String> {
    Ok(state.audio.sound_font().map(|sf| soundfont::gm_programs(&sf)).unwrap_or_default())
}

/// Plays a short phrase with a General MIDI instrument (it replaces what was playing).
#[tauri::command]
pub async fn preview_instrument(state: State<'_, AppState>, program: u8) -> Result<(), String> {
    let program = program.min(127);
    let (events, duration_us) = composition::preview_events(program);
    state.audio.set_channel_mix(&[(0, 100, false)]);
    state.audio.play_sequence(&composition::preview_key(program), events, duration_us, 0)
}

/// Applies the mixer (volume, mute and solo of each track, in track order) right away if the
/// composition is the one loaded in the player. Storing it is `save_composition`'s job.
#[tauri::command]
pub async fn set_composition_mix(
    state: State<'_, AppState>,
    composition_id: String,
    mix: Vec<TrackMixDto>,
) -> Result<(), String> {
    if state.audio.active_key() == Some(composition::playback_key(&composition_id)) {
        state.audio.set_channel_mix(&composition::channel_mix(&mix));
    }
    Ok(())
}

#[tauri::command]
pub async fn get_library_fragments(state: State<'_, AppState>) -> Result<Vec<LibraryFragmentDto>, String> {
    state.vault()?.db.list_library_fragments()
}

/// Compositions that would lose clips if these fragments (or the session's) were deleted.
#[tauri::command]
pub async fn count_composition_uses(
    state: State<'_, AppState>,
    fragment_ids: Vec<String>,
    session_id: Option<String>,
) -> Result<u32, String> {
    state.vault()?.db.count_compositions_using(&fragment_ids, session_id.as_deref())
}

// ---------------------------------------------------------------------------
// Scores (the staff editor)
// ---------------------------------------------------------------------------

#[tauri::command]
pub async fn get_scores(state: State<'_, AppState>) -> Result<Vec<ScoreSummaryDto>, String> {
    state.vault()?.db.list_scores()
}

#[tauri::command]
pub async fn create_score(state: State<'_, AppState>, title: String) -> Result<ScoreDto, String> {
    let title = if title.trim().is_empty() { t!("backend.defaults.scoreTitle") } else { title.trim().to_string() };
    state.vault()?.db.create_score(&title)
}

#[tauri::command]
pub async fn get_score(state: State<'_, AppState>, score_id: String) -> Result<ScoreDto, String> {
    state.vault()?.db.get_score(&score_id)
}

/// Saves the whole score and regenerates its fragment (`frag_<id>.mid`, kept under the same id so
/// the clips that use it survive), then returns it as stored. A score without notes that never had a
/// fragment only stores its notation. An invalid score is refused.
#[tauri::command]
pub async fn save_score(state: State<'_, AppState>, score: ScoreDto) -> Result<ScoreDto, String> {
    let vault = state.vault()?;
    let mut doc = score;
    if doc.title.trim().is_empty() {
        doc.title = t!("backend.defaults.scoreTitle");
    }
    score::check(&doc)?;
    tauri::async_runtime::spawn_blocking(move || {
        let stored = vault.db.get_score(&doc.id)?;
        let fragment = if score::note_count(&doc) > 0 || stored.fragment_id.is_some() {
            let fragment_id = stored.fragment_id.clone().unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
            let path = vault.paths.fragment_file(&fragment_id);
            let duration_ms = score::write_midi(&doc, &path)?;
            Some(ScoreFragment { fragment_id, file_path: path.to_string_lossy().into_owned(), duration_ms })
        } else {
            None
        };
        vault.db.save_score(&doc, fragment.as_ref()).inspect_err(|_| {
            // A fragment that was just created has nothing pointing at its file.
            if let (Some(f), None) = (&fragment, &stored.fragment_id) {
                remove_file_quietly(Path::new(&f.file_path));
            }
        })
    })
    .await
    .map_err(|e| t!("backend.internal", e = e))?
}

/// Deletes the score and its fragment (and the clips that use it).
#[tauri::command]
pub async fn delete_score(state: State<'_, AppState>, score_id: String) -> Result<(), String> {
    let vault = state.vault()?;
    if state.audio.active_key() == Some(score::playback_key(&score_id)) {
        state.audio.stop()?;
    }
    if let Some(path) = vault.db.delete_score(&score_id)? {
        remove_file_quietly(Path::new(&path));
    }
    Ok(())
}

/// The score's MIDI with an explicit piano program, so a previous instrument does not leak in.
fn score_playback(doc: &ScoreDto) -> Result<(Vec<midi_slicer::TimedMidiEvent>, u64), String> {
    score::check(doc)?;
    let (mut events, duration_us) = score::build_events(doc);
    events.insert(0, midi_slicer::TimedMidiEvent::new(0, vec![0xC0, 0]));
    Ok((events, duration_us))
}

/// Plays the score as it is in the editor (saved or not) from `start_ms`; progress reports it as
/// `score:<id>`. Pause, seek, loop and speed are the usual playback commands.
#[tauri::command]
pub async fn play_score(state: State<'_, AppState>, score: ScoreDto, start_ms: u64) -> Result<(), String> {
    let (events, duration_us) = score_playback(&score)?;
    state.audio.set_channel_mix(&[(0, 100, false)]);
    state.audio.play_sequence(&score::playback_key(&score.id), events, duration_us, start_ms)
}

/// Swaps the notes of the score that is playing for the edited ones, keeping the position. It does
/// nothing if another score or file is loaded in the player.
#[tauri::command]
pub async fn update_score_playback(state: State<'_, AppState>, score: ScoreDto) -> Result<(), String> {
    let key = score::playback_key(&score.id);
    if state.audio.active_key().as_deref() == Some(key.as_str()) {
        let (events, duration_us) = score_playback(&score)?;
        state.audio.replace_sequence(&key, events, duration_us);
    }
    Ok(())
}

/// Plays one key for a moment, to hear a note being placed (it replaces what was playing).
#[tauri::command]
pub async fn preview_note(state: State<'_, AppState>, key: u8) -> Result<(), String> {
    let key = key.clamp(score::MIN_KEY, score::MAX_KEY);
    let (events, duration_us) = score::note_events(key);
    state.audio.set_channel_mix(&[(0, 100, false)]);
    state.audio.play_sequence(&score::note_key(key), events, duration_us, 0)
}

// ---------------------------------------------------------------------------
// Practice statistics
// ---------------------------------------------------------------------------

/// Vault setting with the weekly goal in minutes.
const WEEKLY_GOAL_SETTING: &str = "weekly_goal_minutes";
/// One week of practice, at most.
const MAX_WEEKLY_GOAL_MINUTES: u32 = 7 * 24 * 60;

fn parse_iso_date(value: &str) -> Result<&str, String> {
    chrono::NaiveDate::parse_from_str(value, "%Y-%m-%d")
        .map(|_| value)
        .map_err(|_| t!("backend.invalidDate", date = value))
}

/// Practice per day in `[from, to]` (ISO dates) and the weekly goal.
#[tauri::command]
pub async fn get_practice_stats(state: State<'_, AppState>, from: String, to: String) -> Result<PracticeStatsDto, String> {
    let vault = state.vault()?;
    let days = vault.db.practice_days(parse_iso_date(&from)?, parse_iso_date(&to)?)?;
    let weekly_goal_minutes = vault
        .db
        .get_setting(WEEKLY_GOAL_SETTING)?
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    Ok(PracticeStatsDto { days, weekly_goal_minutes })
}

/// Sets the weekly goal (0 = no goal). Returns the value stored.
#[tauri::command]
pub async fn set_weekly_goal(state: State<'_, AppState>, minutes: u32) -> Result<u32, String> {
    let vault = state.vault()?;
    let minutes = minutes.min(MAX_WEEKLY_GOAL_MINUTES);
    vault.db.set_setting(WEEKLY_GOAL_SETTING, &minutes.to_string())?;
    Ok(minutes)
}

// ---------------------------------------------------------------------------
// Sessions, fragments and comments
// ---------------------------------------------------------------------------

#[tauri::command]
pub async fn get_sessions(state: State<'_, AppState>) -> Result<Vec<SessionSummaryDto>, String> {
    let vault = state.vault()?;
    vault.db.list_sessions()
}

#[tauri::command]
pub async fn get_session_detail(state: State<'_, AppState>, session_id: String) -> Result<SessionDetailDto, String> {
    let vault = state.vault()?;
    vault.db.get_session_detail(&session_id)
}

#[tauri::command]
pub async fn create_session(state: State<'_, AppState>, title: String, bpm: u32) -> Result<SessionDetailDto, String> {
    let vault = state.vault()?;
    let title = if title.trim().is_empty() { t!("backend.defaults.sessionTitle") } else { title.trim().to_string() };
    let session = vault.db.create_session(&title, bpm.clamp(40, 240))?;
    vault.db.get_session_detail(&session.id)
}

#[tauri::command]
pub async fn update_session(
    state: State<'_, AppState>,
    session_id: String,
    title: String,
    bpm: u32,
    markdown_notes: String,
) -> Result<(), String> {
    let vault = state.vault()?;
    vault.db.update_session(&session_id, title.trim(), bpm.clamp(40, 240), &markdown_notes)?;
    Ok(())
}

#[tauri::command]
pub async fn delete_session(state: State<'_, AppState>, session_id: String) -> Result<(), String> {
    let vault = state.vault()?;
    state.ensure_not_recording(&session_id)?;
    state.audio.stop()?;
    for path in vault.db.delete_session(&session_id)? {
        remove_file_quietly(Path::new(&path));
    }
    vault.remove_history_dir(&session_id);
    Ok(())
}

/// Safe file name: only `[A-Za-z0-9._-]`, no paths, with an image extension.
fn sanitize_image_name(file_name: &str, bytes: &[u8]) -> String {
    let base = Path::new(file_name).file_name().and_then(|n| n.to_str()).unwrap_or("image");
    let mut clean: String = base
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') { c } else { '_' })
        .collect();
    clean = clean.trim_matches('.').to_string();
    if clean.is_empty() {
        clean = "image".into();
    }
    let has_ext = Path::new(&clean)
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| matches!(e.to_ascii_lowercase().as_str(), "png" | "jpg" | "jpeg" | "gif" | "webp"))
        .unwrap_or(false);
    if !has_ext {
        let ext = if bytes.starts_with(&[0x89, b'P', b'N', b'G']) {
            "png"
        } else if bytes.starts_with(&[0xFF, 0xD8]) {
            "jpg"
        } else if bytes.starts_with(b"GIF8") {
            "gif"
        } else if bytes.len() > 12 && &bytes[8..12] == b"WEBP" {
            "webp"
        } else {
            "png"
        };
        clean = format!("{clean}.{ext}");
    }
    clean
}

#[tauri::command]
pub async fn save_session_image(
    state: State<'_, AppState>,
    session_id: String,
    file_name: String,
    base64_data: String,
) -> Result<String, String> {
    let vault = state.vault()?;
    // Tolerates a `data:image/png;base64,` prefix in case the frontend sends it.
    let payload = base64_data.split_once(',').map(|(_, b)| b).unwrap_or(&base64_data);
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(payload.trim())
        .map_err(|e| t!("backend.image.invalidBase64", e = e))?;
    if bytes.is_empty() {
        return Err(t!("backend.image.empty"));
    }
    vault.db.get_session(&session_id)?;

    let short_id = uuid::Uuid::new_v4().simple().to_string();
    let name = format!("{}_{}", &short_id[..8], sanitize_image_name(&file_name, &bytes));
    let dest = vault.paths.media_dir.join(name);
    std::fs::write(&dest, &bytes).map_err(|e| t!("backend.image.saveFailed", e = e))?;
    if let Err(e) = vault.db.insert_media(&session_id, &dest.to_string_lossy()) {
        remove_file_quietly(&dest);
        return Err(e);
    }
    // The Markdown stores the path relative to the vault, so it still works on another computer.
    vault
        .paths
        .to_relative(&dest)
        .ok_or_else(|| t!("backend.image.outsideVault", path = dest.display()))
}

#[tauri::command]
pub async fn update_fragment_meta(
    state: State<'_, AppState>,
    fragment_id: String,
    title: String,
    explanation: String,
) -> Result<(), String> {
    let vault = state.vault()?;
    vault.db.update_fragment_meta(&fragment_id, title.trim(), &explanation)?;
    Ok(())
}

#[tauri::command]
pub async fn delete_fragment(state: State<'_, AppState>, fragment_id: String) -> Result<(), String> {
    let vault = state.vault()?;
    state.audio.stop()?;
    let path = vault.db.delete_fragment(&fragment_id)?;
    remove_file_quietly(Path::new(&path));
    Ok(())
}

#[tauri::command]
pub async fn add_timeline_comment(
    state: State<'_, AppState>,
    fragment_id: String,
    timestamp_ms: u64,
    content: String,
) -> Result<TimelineCommentDto, String> {
    let vault = state.vault()?;
    let content = content.trim();
    if content.is_empty() {
        return Err(t!("backend.commentEmpty"));
    }
    let comment = vault.db.add_timeline_comment(&fragment_id, timestamp_ms, content)?;
    Ok(comment)
}

#[tauri::command]
pub async fn delete_timeline_comment(state: State<'_, AppState>, comment_id: String) -> Result<(), String> {
    let vault = state.vault()?;
    vault.db.delete_timeline_comment(&comment_id)?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Challenge mode: melodies, attempts and the live challenge
// ---------------------------------------------------------------------------

/// The challenge in progress (one at a time; it uses the MIDI capture like a recording).
pub struct ActiveChallenge {
    runner: ChallengeRunner,
    melody: MelodyDto,
    tempo_pct: u32,
    bpm: u32,
    latency_us: u64,
    vault: Arc<Vault>,
    /// Global playback speed before the attempt: the guide changes it and it is restored at the end.
    previous_rate: f32,
}

/// Copies `source` into the vault as a new melody and registers it.
async fn add_melody(
    vault: Arc<Vault>,
    source: PathBuf,
    title: String,
    origin: MelodySource,
    source_fragment_id: Option<String>,
) -> Result<MelodyDto, String> {
    let id = uuid::Uuid::new_v4().to_string();
    let dest = vault.paths.melody_file(&id);
    let frozen = {
        let dest = dest.clone();
        tauri::async_runtime::spawn_blocking(move || challenge::freeze_melody(&source, &dest))
            .await
            .map_err(|e| t!("backend.internal", e = e))??
    };
    let now = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let melody = MelodyDto {
        id,
        title,
        source: origin,
        source_fragment_id,
        file_path: dest.to_string_lossy().into_owned(),
        bpm: frozen.bpm,
        duration_ms: frozen.duration_ms,
        note_count: frozen.note_count,
        created_at: now.clone(),
        updated_at: now,
    };
    vault.db.insert_melody(&melody).inspect_err(|_| remove_file_quietly(&dest))
}

impl AppState {
    fn challenge_melody_id(&self) -> Option<String> {
        lock_ignoring_poison(&self.challenge).as_ref().map(|c| c.melody.id.clone())
    }

    /// Ends the challenge in progress and saves the attempt. `None` if there was none (it had
    /// already ended); `attempt: None` if it was stopped by hand before a single note was played.
    pub fn finish_challenge(&self, completed: bool) -> Option<ChallengeFinished> {
        let active = lock_ignoring_poison(&self.challenge).take()?;
        Some(match self.save_attempt(active, completed) {
            Ok(attempt) => ChallengeFinished { attempt, error: None },
            Err(e) => ChallengeFinished { attempt: None, error: Some(e) },
        })
    }

    /// Ends the challenge and tells the frontend through `challenge-finished`, whichever way it
    /// ended (on its own or by hand), so there is a single path to the result.
    pub fn finish_challenge_and_emit(&self, app: &tauri::AppHandle, completed: bool) {
        if let Some(finished) = self.finish_challenge(completed) {
            let _ = app.emit(crate::EVENT_CHALLENGE_FINISHED, finished);
        }
    }

    fn save_attempt(&self, active: ActiveChallenge, completed: bool) -> Result<Option<AttemptDto>, String> {
        let outcome = active.runner.stop();
        if let Err(e) = self.recorder.stop_without_saving() {
            log::warn!("{e}");
        }
        self.audio.set_metronome(false, active.bpm);
        self.audio.set_live_synth(false);
        let _ = self.audio.stop();
        self.audio.set_playback_rate(active.previous_rate);

        let played_notes = outcome.played.iter().any(|e| midi_slicer::as_note_on(&e.bytes).is_some());
        if !completed && !played_notes {
            return Ok(None);
        }
        let id = uuid::Uuid::new_v4().to_string();
        let played_path = active.vault.paths.attempt_file(&id);
        let played_midi_path = match midi_slicer::write_smf(&played_path, &outcome.played, active.bpm) {
            Ok(()) => Some(played_path.to_string_lossy().into_owned()),
            Err(e) => {
                log::warn!("{e}");
                None
            }
        };
        let r = outcome.result;
        let attempt = AttemptDto {
            summary: AttemptSummaryDto {
                id,
                melody_id: active.melody.id.clone(),
                created_at: chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
                tempo_pct: active.tempo_pct,
                bpm: active.bpm,
                completed,
                score: r.score,
                accuracy: r.accuracy,
                hits: r.hits,
                perfect: r.perfect,
                misses: r.misses,
                wrong: r.wrong,
                extra: r.extra,
                mean_offset_ms: r.mean_offset_ms,
                mean_abs_offset_ms: r.mean_abs_offset_ms,
                latency_comp_ms: (active.latency_us / 1000) as u32,
                duration_ms: outcome.duration_ms,
            },
            played_midi_path,
            details: r.details,
        };
        match active.vault.db.insert_attempt(&attempt) {
            Ok(a) => Ok(Some(a)),
            Err(e) => {
                remove_file_quietly(&played_path);
                Err(e)
            }
        }
    }
}

fn lock_ignoring_poison<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

#[tauri::command]
pub async fn get_melodies(state: State<'_, AppState>) -> Result<Vec<MelodySummaryDto>, String> {
    let vault = state.vault()?;
    vault.db.list_melodies()
}

#[tauri::command]
pub async fn get_melody_detail(state: State<'_, AppState>, melody_id: String) -> Result<MelodyDetailDto, String> {
    let vault = state.vault()?;
    let melody = vault.db.get_melody(&melody_id)?;
    let notes = {
        let path = PathBuf::from(&melody.file_path);
        tauri::async_runtime::spawn_blocking(move || challenge::load_notes(&path))
            .await
            .map_err(|e| t!("backend.internal", e = e))??
    };
    let attempts = vault.db.list_attempts(&melody_id)?;
    let score = match vault.db.get_melody_score(&melody_id)? {
        Some(score) => Some(score),
        // Made before copies were kept: the score its fragment still belongs to (the frontend checks it fits).
        None => match &melody.source_fragment_id {
            Some(fragment_id) => vault.db.score_of_fragment(fragment_id)?,
            None => None,
        },
    };
    Ok(MelodyDetailDto { melody, notes: challenge::note_dtos(&notes), score, attempts })
}

#[tauri::command]
pub async fn create_melody_from_fragment(
    state: State<'_, AppState>,
    fragment_id: String,
    title: Option<String>,
) -> Result<MelodyDto, String> {
    let vault = state.vault()?;
    let fragment = vault.db.get_fragment(&fragment_id)?;
    let title = title.map(|t| t.trim().to_string()).filter(|t| !t.is_empty()).unwrap_or(fragment.title);
    let score = vault.db.score_of_fragment(&fragment_id)?;
    let melody = add_melody(vault.clone(), PathBuf::from(fragment.file_path), title, MelodySource::Fragment, Some(fragment_id)).await?;
    // A melody from a score keeps a frozen copy of the notation, to show it on a staff.
    if let Some(score) = score {
        if let Err(e) = vault.db.set_melody_score(&melody.id, &score) {
            log::warn!("Could not keep the score of melody {}: {e}", melody.id);
        }
    }
    Ok(melody)
}

#[tauri::command]
pub async fn import_melody(state: State<'_, AppState>, path: String, title: Option<String>) -> Result<MelodyDto, String> {
    let vault = state.vault()?;
    let source = PathBuf::from(&path);
    let title = title
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty())
        .or_else(|| source.file_stem().map(|s| s.to_string_lossy().into_owned()))
        .unwrap_or_else(|| t!("backend.defaults.melodyTitle"));
    add_melody(vault, source, title, MelodySource::Import, None).await
}

#[tauri::command]
pub async fn rename_melody(state: State<'_, AppState>, melody_id: String, title: String) -> Result<MelodyDto, String> {
    let vault = state.vault()?;
    let title = title.trim();
    if title.is_empty() {
        return Err(t!("backend.challenge.titleEmpty"));
    }
    vault.db.rename_melody(&melody_id, title)
}

#[tauri::command]
pub async fn delete_melody(state: State<'_, AppState>, melody_id: String) -> Result<(), String> {
    let vault = state.vault()?;
    if state.challenge_melody_id().as_deref() == Some(melody_id.as_str()) {
        return Err(t!("backend.challenge.melodyInUse"));
    }
    state.audio.stop()?;
    for path in vault.db.delete_melody(&melody_id)? {
        remove_file_quietly(Path::new(&path));
    }
    Ok(())
}

/// Adds again the starter melodies the vault does not have; returns the ones added.
#[tauri::command]
pub async fn add_starter_melodies(state: State<'_, AppState>) -> Result<Vec<MelodyDto>, String> {
    let vault = state.vault()?;
    tauri::async_runtime::spawn_blocking(move || starter_melodies::add_missing(&vault.db, &vault.paths))
        .await
        .map_err(|e| t!("backend.internal", e = e))?
}

#[tauri::command]
pub async fn delete_attempt(state: State<'_, AppState>, attempt_id: String) -> Result<(), String> {
    let vault = state.vault()?;
    if let Some(path) = vault.db.delete_attempt(&attempt_id)? {
        remove_file_quietly(Path::new(&path));
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub async fn start_challenge(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    melody_id: String,
    port_id: String,
    tempo_pct: u32,
    metronome_on: bool,
    guide_on: bool,
    live_synth_on: bool,
) -> Result<ChallengeStarted, String> {
    let vault = state.vault()?;
    if state.recorder.is_recording() {
        return Err(t!("backend.challenge.busy"));
    }
    let melody = vault.db.get_melody(&melody_id)?;
    let notes = {
        let path = PathBuf::from(&melody.file_path);
        tauri::async_runtime::spawn_blocking(move || challenge::load_notes(&path))
            .await
            .map_err(|e| t!("backend.internal", e = e))??
    };
    if notes.is_empty() {
        return Err(t!("backend.challenge.noNotes"));
    }
    let tempo_pct = challenge::clamp_tempo_pct(tempo_pct);
    let bpm = challenge::effective_bpm(melody.bpm, tempo_pct);
    let latency_us = u64::from(state.audio.output_latency_us());
    let previous_rate = state.audio.playback_rate();

    state.audio.stop()?;
    state.audio.set_live_synth(live_synth_on);
    // The count-in always clicks; afterwards the metronome stays only if it was asked for.
    state.audio.restart_metronome(bpm);

    let emitter = {
        let (a1, a2, a3) = (app.clone(), app.clone(), app.clone());
        let audio = state.audio.clone();
        let guide = PathBuf::from(&melody.file_path);
        ChallengeEmitter {
            note: Arc::new(move |e| {
                let _ = a1.emit(crate::EVENT_CHALLENGE_NOTE, e);
            }),
            progress: Arc::new(move |p| {
                let _ = a2.emit(crate::EVENT_CHALLENGE_PROGRESS, p);
            }),
            go: Arc::new(move || {
                if !metronome_on {
                    audio.set_metronome(false, bpm);
                }
                if guide_on {
                    audio.set_playback_rate(tempo_pct as f32 / 100.0);
                    if let Err(e) = audio.play_file(&guide, 0) {
                        log::warn!("{e}");
                    }
                }
            }),
            time_up: Arc::new(move || a3.state::<AppState>().finish_challenge_and_emit(&a3, true)),
        }
    };
    let runner = ChallengeRunner::start(notes, tempo_pct, bpm, latency_us, emitter);
    let started = ChallengeStarted {
        melody_id: melody.id.clone(),
        tempo_pct,
        bpm,
        count_in_ms: runner.count_in_us() / 1000,
        latency_comp_ms: (latency_us / 1000) as u32,
        window_ms: (runner.window_us() / 1000) as u32,
    };
    let monitor = state.audio.clone();
    let scorer = runner.sink();
    let sink: MidiSink = Arc::new(move |bytes: &[u8]| {
        monitor.send_live_midi(bytes);
        scorer(bytes);
    });
    let script = runner.script();
    *lock_ignoring_poison(&state.challenge) =
        Some(ActiveChallenge { runner, melody, tempo_pct, bpm, latency_us, vault, previous_rate });
    if let Err(e) = state.recorder.start_scripted(&port_id, script, sink) {
        if let Some(active) = lock_ignoring_poison(&state.challenge).take() {
            active.runner.stop();
        }
        state.audio.set_metronome(false, bpm);
        state.audio.set_live_synth(false);
        return Err(e);
    }
    Ok(started)
}

/// Stops the challenge by hand. The attempt is kept as not completed, unless nothing was played;
/// the result arrives through `challenge-finished`.
#[tauri::command]
pub async fn stop_challenge(app: tauri::AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    state.finish_challenge_and_emit(&app, false);
    Ok(())
}

// ---------------------------------------------------------------------------
// SoundFont (synthesizer sound)
// ---------------------------------------------------------------------------

fn soundfont_info(state: &AppState) -> SoundfontInfo {
    let (current, loading) = {
        let s = state.soundfont.lock().unwrap_or_else(|p| p.into_inner());
        (s.current.to_string_lossy().into_owned(), s.loading)
    };
    SoundfontInfo { current_path: current, loading, candidates: soundfont::discover(&state.dirs) }
}

#[tauri::command]
pub async fn get_soundfont_info(state: State<'_, AppState>) -> Result<SoundfontInfo, String> {
    Ok(soundfont_info(&state))
}

/// Loads the given SoundFont (can take a few seconds with large files) and remembers it.
#[tauri::command]
pub async fn set_soundfont(state: State<'_, AppState>, path: String) -> Result<SoundfontInfo, String> {
    let path = PathBuf::from(path.trim());
    let is_sf2 = path.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("sf2"));
    if !is_sf2 || !path.is_file() {
        return Err(t!("backend.soundfont.invalidFile"));
    }
    {
        let mut s = state.soundfont.lock().unwrap_or_else(|p| p.into_inner());
        if s.loading {
            return Err(t!("backend.soundfont.busy"));
        }
        s.loading = true;
    }
    let audio = state.audio.clone();
    let target = path.clone();
    let result = tauri::async_runtime::spawn_blocking(move || audio.load_soundfont(&target))
        .await
        .map_err(|e| t!("backend.internal", e = e))
        .and_then(|r| r);
    {
        let mut s = state.soundfont.lock().unwrap_or_else(|p| p.into_inner());
        s.loading = false;
        if result.is_ok() {
            s.current = path.clone();
        }
    }
    result?;
    {
        let mut config = state.config.lock().unwrap_or_else(|p| p.into_inner());
        config.soundfont_path = Some(path.to_string_lossy().into_owned());
        state.save_config(&config);
    }
    Ok(soundfont_info(&state))
}

// ---------------------------------------------------------------------------
// Vault
// ---------------------------------------------------------------------------

/// Opens the vault in `dir` and makes it current: closes the previous one, remembers it in the
/// configuration, adopts the SoundFont the previous version stored in the database and lets
/// the asset protocol serve its images.
pub fn activate_vault<R: Runtime>(app: &AppHandle<R>, state: &AppState, dir: &Path, force: bool) -> Result<VaultOpenResult, String> {
    let dir = vault::normalize(dir);
    if state.current_vault().is_some_and(|v| v.paths.base == dir) {
        return Ok(VaultOpenResult { info: state.vault_info(), opened: true, lock_warning: None });
    }
    if state.recorder.is_recording() {
        return Err(t!("backend.stopRecordingToSwitchVault"));
    }
    // Checked before closing the current one: if the new one is invalid or locked, it stays open.
    if let Some(msg) = vault::precheck(&dir, force)? {
        return Ok(VaultOpenResult { info: state.vault_info(), opened: false, lock_warning: Some(msg) });
    }
    state.close_vault()?;
    let opened = match vault::open_vault(&dir, true)? {
        OpenOutcome::Opened(v) => v,
        OpenOutcome::Locked(msg) => {
            return Ok(VaultOpenResult { info: state.vault_info(), opened: false, lock_warning: Some(msg) })
        }
    };

    if let Err(e) = app.asset_protocol_scope().allow_directory(&opened.paths.base, true) {
        log::warn!("Could not allow access to the vault's images: {e}");
    }
    {
        let mut config = state.config.lock().unwrap_or_else(|p| p.into_inner());
        if let Ok(Some(sf)) = opened.db.get_setting(soundfont::LEGACY_SETTING_SOUNDFONT_PATH) {
            if config.soundfont_path.is_none() {
                config.soundfont_path = Some(sf);
            }
            let _ = opened.db.delete_setting(soundfont::LEGACY_SETTING_SOUNDFONT_PATH);
        }
        config.set_current(&dir.to_string_lossy());
        state.save_config(&config);
    }
    // A vault opened for the first time with the challenge mode gets the starter melodies.
    if let Err(e) = starter_melodies::seed_once(&opened.db, &opened.paths) {
        log::warn!("Could not add the starter melodies: {e}");
    }
    *state.vault.write().unwrap_or_else(|p| p.into_inner()) = Some(Arc::new(opened));
    Ok(VaultOpenResult { info: state.vault_info(), opened: true, lock_warning: None })
}

#[tauri::command]
pub async fn get_vault_info(state: State<'_, AppState>) -> Result<VaultInfo, String> {
    Ok(state.vault_info())
}

/// Creates an empty vault in `path` (a new or empty folder) and opens it.
#[tauri::command]
pub async fn create_vault<R: Runtime>(app: AppHandle<R>, state: State<'_, AppState>, path: String) -> Result<VaultInfo, String> {
    let dir = PathBuf::from(path.trim());
    vault::create_vault(&dir)?;
    activate_vault(&app, &state, &dir, false).map(|r| r.info)
}

/// Opens an existing vault. If it seems to be open on another computer it returns
/// `opened = false` and the warning; the frontend can retry with `force = true`.
#[tauri::command]
pub async fn open_vault<R: Runtime>(
    app: AppHandle<R>,
    state: State<'_, AppState>,
    path: String,
    force: bool,
) -> Result<VaultOpenResult, String> {
    activate_vault(&app, &state, Path::new(path.trim()), force)
}

/// Creates a vault in `path` with the previous version's data (moved into it) and opens it.
#[tauri::command]
pub async fn import_legacy_data<R: Runtime>(app: AppHandle<R>, state: State<'_, AppState>, path: String) -> Result<VaultInfo, String> {
    if state.recorder.is_recording() {
        return Err(t!("backend.stopRecordingToImport"));
    }
    let dest = PathBuf::from(path.trim());
    let legacy = state.dirs.data_dir.clone();
    // The old database cannot be open while it is being moved.
    if state.current_vault().is_some_and(|v| vault::normalize(&v.paths.base) == vault::normalize(&legacy)) {
        state.close_vault()?;
    }
    {
        let (legacy, dest) = (legacy.clone(), dest.clone());
        tauri::async_runtime::spawn_blocking(move || vault::import_legacy(&legacy, &dest))
            .await
            .map_err(|e| t!("backend.internal", e = e))??;
    }
    activate_vault(&app, &state, &dest, false).map(|r| r.info)
}

/// Closes the current vault (to choose another one). The app goes back to the welcome screen.
#[tauri::command]
pub async fn close_vault(state: State<'_, AppState>) -> Result<VaultInfo, String> {
    state.close_vault()?;
    {
        let mut config = state.config.lock().unwrap_or_else(|p| p.into_inner());
        config.current_vault = None;
        state.save_config(&config);
    }
    Ok(state.vault_info())
}

/// Forgets a vault from the recent list (deletes nothing on disk).
#[tauri::command]
pub async fn forget_recent_vault(state: State<'_, AppState>, path: String) -> Result<VaultInfo, String> {
    {
        let mut config = state.config.lock().unwrap_or_else(|p| p.into_inner());
        config.recent_vaults.retain(|p| p != &path);
        state.save_config(&config);
    }
    Ok(state.vault_info())
}

/// Opens the vault folder in the file manager.
#[tauri::command]
pub async fn reveal_vault(state: State<'_, AppState>) -> Result<(), String> {
    let vault = state.vault()?;
    open_with_desktop(vault.paths.base.as_os_str()).map_err(|e| t!("backend.revealFailed", e = e))
}

/// Opens a path or URL with the desktop's default application (`open` on macOS, `explorer` on
/// Windows, `xdg-open` elsewhere).
fn open_with_desktop(arg: &OsStr) -> std::io::Result<()> {
    if cfg!(target_os = "android") {
        // There is no `xdg-open` and no file manager to reveal a folder in.
        return Err(std::io::Error::new(std::io::ErrorKind::Unsupported, "not available on Android"));
    }
    let program = if cfg!(target_os = "macos") {
        "open"
    } else if cfg!(windows) {
        "explorer"
    } else {
        "xdg-open"
    };
    std::process::Command::new(program).arg(arg).spawn().map(|mut child| {
        // Reaps the process when it exits so no zombies are left.
        std::thread::spawn(move || {
            let _ = child.wait();
        });
    })
}

// ---------------------------------------------------------------------------
// About
// ---------------------------------------------------------------------------

/// Read from `Cargo.toml` at compile time; release-please keeps its version up to date.
fn app_info() -> AppInfo {
    AppInfo {
        name: "Piano Practice Tracker".into(),
        version: env!("CARGO_PKG_VERSION").into(),
        authors: env!("CARGO_PKG_AUTHORS")
            .split(':')
            .map(|a| a.split('<').next().unwrap_or(a).trim().to_string())
            .filter(|a| !a.is_empty())
            .collect(),
        license: env!("CARGO_PKG_LICENSE").into(),
        homepage: env!("CARGO_PKG_HOMEPAGE").into(),
        repository: env!("CARGO_PKG_REPOSITORY").into(),
        tauri_version: tauri::VERSION.into(),
    }
}

/// A free General MIDI SoundFont suggested where the system has none to install (macOS).
const GM_SOUNDFONT_URL: &str = "https://github.com/mrbumpy409/GeneralUser-GS";

fn app_link_url(link: AppLink) -> String {
    let info = app_info();
    match link {
        AppLink::Homepage => info.homepage,
        AppLink::Repository => info.repository,
        AppLink::License => format!("{}/blob/main/LICENSE", info.repository),
        AppLink::GmSoundfont => GM_SOUNDFONT_URL.into(),
    }
}

#[tauri::command]
pub async fn get_app_info() -> Result<AppInfo, String> {
    Ok(app_info())
}

/// Opens one of the app's links in the browser.
#[tauri::command]
pub async fn open_app_link(target: AppLink) -> Result<(), String> {
    open_with_desktop(OsStr::new(&app_link_url(target))).map_err(|e| t!("backend.openLinkFailed", e = e))
}

// ---------------------------------------------------------------------------
// Language
// ---------------------------------------------------------------------------

fn language_info(config: &AppConfig) -> LanguageInfo {
    LanguageInfo {
        preference: config.language.clone(),
        effective: i18n::current().to_string(),
        system: i18n::system_language().to_string(),
    }
}

#[tauri::command]
pub async fn get_language(state: State<'_, AppState>) -> Result<LanguageInfo, String> {
    Ok(language_info(&state.config.lock().unwrap_or_else(|p| p.into_inner())))
}

/// Changes the language of the backend messages and remembers it; `None` goes back to the system language.
#[tauri::command]
pub async fn set_language(state: State<'_, AppState>, language: Option<String>) -> Result<LanguageInfo, String> {
    let preference = language.as_deref().and_then(i18n::normalize).map(str::to_string);
    i18n::set_language(i18n::resolve(preference.as_deref()));
    let mut config = state.config.lock().unwrap_or_else(|p| p.into_inner());
    config.language = preference;
    state.save_config(&config);
    Ok(language_info(&config))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::midi_slicer::TimedMidiEvent;
    use crate::sf2_builder;
    use tauri::async_runtime::block_on;
    use tauri::test::{mock_app, MockRuntime};

    /// App state on temporary folders, with a headless audio engine and a vault already open.
    struct Fixture {
        app: tauri::App<MockRuntime>,
        /// Canonical path of `_tmp`: vaults are stored canonicalized, and on macOS the temp dir
        /// is under `/var`, a symlink to `/private/var`.
        root: PathBuf,
        _tmp: tempfile::TempDir,
    }

    impl Fixture {
        fn new() -> Self {
            let tmp = tempfile::tempdir().unwrap();
            let root = tmp.path().canonicalize().unwrap();
            let dirs = AppDirs::new(root.join("data"), root.join("config"));
            dirs.ensure_dirs().unwrap();
            let sf2 = sf2_builder::ensure_soundfont(&dirs.sf2_file).unwrap();
            let audio = Arc::new(AudioEngine::new_headless(&sf2, Arc::new(|_| {})));
            let app = mock_app();
            app.manage(AppState {
                dirs,
                config: Mutex::new(AppConfig::default()),
                vault: RwLock::new(None),
                recorder: MidiRecorder::new(),
                audio,
                recording_session: Mutex::new(None),
                soundfont: Arc::new(Mutex::new(SoundfontState { current: sf2, loading: false })),
                challenge: Mutex::new(None),
            });
            let fx = Fixture { app, root, _tmp: tmp };
            block_on(create_vault(fx.handle(), fx.state(), fx.path("vault"))).unwrap();
            fx
        }

        fn state(&self) -> State<'_, AppState> {
            self.app.state::<AppState>()
        }

        fn handle(&self) -> AppHandle<MockRuntime> {
            self.app.handle().clone()
        }

        fn path(&self, name: &str) -> String {
            self.root.join(name).to_string_lossy().into_owned()
        }

        fn vault(&self) -> Arc<Vault> {
            self.state().vault().unwrap()
        }

        /// A session whose raw take has notes in [0, 10) s and [15, 25) s.
        fn session_with_take(&self) -> SessionDto {
            let detail = block_on(create_session(self.state(), "  Monday ".into(), 500)).unwrap();
            let id = detail.session.id;
            let vault = self.vault();
            let raw = vault.paths.raw_session_file(&id);
            let mut events = Vec::new();
            for ms in (0..10_000).chain(15_000..25_000).step_by(500) {
                let key = 60 + (ms / 500 % 12) as u8;
                events.push(TimedMidiEvent::new(ms * 1000, vec![0x90, key, 80]));
                events.push(TimedMidiEvent::new((ms + 500) * 1000, vec![0x80, key, 0]));
            }
            midi_slicer::write_smf(&raw, &events, 120).unwrap();
            vault.db.set_session_raw_midi(&id, &raw.to_string_lossy(), 25_000).unwrap()
        }

        fn add_fragment(&self, session_id: &str) -> FragmentDto {
            let req = ExtractFragmentReq {
                session_id: session_id.into(),
                start_ms: 0,
                end_ms: 5_000,
                title: "  ".into(),
                explanation: " First bars ".into(),
                piece_id: None,
                passage: String::new(),
            };
            block_on(extract_midi_fragment(self.state(), req)).unwrap().fragment
        }
    }

    fn composition_with(doc: CompositionDto, fragment: &FragmentDto) -> CompositionDto {
        let mut doc = doc;
        doc.tracks[0].clips.push(CompositionClipDto {
            id: String::new(),
            fragment_id: fragment.id.clone(),
            start_ms: 0,
            trim_start_ms: 0,
            length_ms: fragment.duration_ms,
            repeats: 2,
            transpose: 0,
            rate_pct: 100,
            fragment_title: String::new(),
            fragment_file_path: String::new(),
            fragment_duration_ms: 0,
            fragment_bpm: 0,
            fragment_score_id: None,
        });
        doc
    }

    #[test]
    fn app_info_comes_from_cargo_toml() {
        let info = app_info();
        assert_eq!(info.version, env!("CARGO_PKG_VERSION"));
        assert!(!info.version.is_empty());
        assert_eq!(info.license, "MIT");
        assert_eq!(info.authors, ["Francisco Manzano"]);
        for link in [AppLink::Homepage, AppLink::Repository, AppLink::License, AppLink::GmSoundfont] {
            assert!(app_link_url(link).starts_with("https://"), "{link:?}");
        }
        assert!(app_link_url(AppLink::License).ends_with("/blob/main/LICENSE"));
        assert_eq!(block_on(get_app_info()).unwrap(), info);
    }

    #[test]
    fn sanitizes_image_names() {
        let png = [0x89, b'P', b'N', b'G', 0, 0];
        assert_eq!(sanitize_image_name("../../etc/passwd", &png), "passwd.png");
        assert_eq!(sanitize_image_name("my photo.JPG", &[]), "my_photo.JPG");
        assert_eq!(sanitize_image_name("", &[0xFF, 0xD8, 0]), "image.jpg");
        assert_eq!(sanitize_image_name("...", &png), "image.png");
        assert_eq!(sanitize_image_name("anim", b"GIF89a"), "anim.gif");
        assert_eq!(sanitize_image_name("pic", b"RIFF\0\0\0\0WEBPVP8 "), "pic.webp");
        assert_eq!(sanitize_image_name("data.bin", b"??"), "data.bin.png");
    }

    #[test]
    fn adds_the_export_extension_and_checks_dates() {
        assert_eq!(with_extension("/out/take".into(), "wav"), PathBuf::from("/out/take.wav"));
        assert_eq!(with_extension("/out/take.WAV".into(), "wav"), PathBuf::from("/out/take.WAV"));
        assert_eq!(with_extension("/out/take.mid".into(), "wav"), PathBuf::from("/out/take.mid.wav"));
        assert_eq!(parse_iso_date("2026-10-22"), Ok("2026-10-22"));
        assert!(parse_iso_date("22/10/2026").is_err());
    }

    #[test]
    fn data_commands_need_an_open_vault() {
        let fx = Fixture::new();
        let info = block_on(close_vault(fx.state())).unwrap();
        assert_eq!(info.current, None);
        assert_eq!(block_on(get_sessions(fx.state())).unwrap_err(), t!("backend.noVault"));
        assert!(block_on(get_pieces(fx.state())).is_err());
        assert!(block_on(get_compositions(fx.state())).is_err());
        assert!(block_on(reveal_vault(fx.state())).is_err());
    }

    #[test]
    fn creates_opens_and_forgets_vaults() {
        let fx = Fixture::new();
        let first = fx.path("vault");
        let info = block_on(get_vault_info(fx.state())).unwrap();
        assert_eq!(info.current.as_deref(), Some(first.as_str()));
        assert!(fx.state().config.lock().unwrap().recent_vaults.contains(&first));
        assert!(fx.root.join("config/config.json").is_file());

        // Opening the vault that is already open changes nothing.
        let again = block_on(open_vault(fx.handle(), fx.state(), first.clone(), false)).unwrap();
        assert!(again.opened);

        // A second vault replaces the first one, which stays in the recent list.
        let second = fx.path("second");
        let info = block_on(create_vault(fx.handle(), fx.state(), second.clone())).unwrap();
        assert_eq!(info.current.as_deref(), Some(second.as_str()));
        assert!(block_on(create_vault(fx.handle(), fx.state(), second.clone())).is_err(), "not an empty folder");

        let back = block_on(open_vault(fx.handle(), fx.state(), format!(" {first} "), false)).unwrap();
        assert!(back.opened);
        assert_eq!(back.info.current.as_deref(), Some(first.as_str()));
        assert!(block_on(open_vault(fx.handle(), fx.state(), fx.path("missing"), false)).is_err());

        let info = block_on(forget_recent_vault(fx.state(), second.clone())).unwrap();
        assert!(info.recent.iter().all(|r| r.path != second));
    }

    #[test]
    fn imports_the_previous_version_data() {
        let fx = Fixture::new();
        // The old layout: a database (made here by a vault) in the app data folder.
        let legacy = fx.state().dirs.data_dir.clone();
        let old = vault::open_vault(&{
            let dir = fx.root.join("old");
            vault::create_vault(&dir).unwrap();
            dir
        }, true)
        .unwrap();
        let OpenOutcome::Opened(old) = old else { panic!("locked") };
        old.db.create_session("Old session", 90).unwrap();
        old.release_lock();
        drop(old);
        std::fs::copy(fx.root.join("old").join(crate::paths::DB_FILE_NAME), legacy.join(crate::paths::DB_FILE_NAME)).unwrap();

        let info = block_on(import_legacy_data(fx.handle(), fx.state(), fx.path("imported"))).unwrap();
        assert_eq!(info.current.as_deref(), Some(fx.path("imported").as_str()));
        let sessions = block_on(get_sessions(fx.state())).unwrap();
        assert_eq!(sessions.iter().map(|s| s.title.as_str()).collect::<Vec<_>>(), ["Old session"]);
    }

    #[test]
    fn session_lifecycle() {
        let fx = Fixture::new();
        let detail = block_on(create_session(fx.state(), "   ".into(), 10)).unwrap();
        assert_eq!(detail.session.title, t!("backend.defaults.sessionTitle"));
        assert_eq!(detail.session.bpm, 40);
        let id = detail.session.id.clone();

        block_on(update_session(fx.state(), id.clone(), " Scales ".into(), 300, "# Notes".into())).unwrap();
        let detail = block_on(get_session_detail(fx.state(), id.clone())).unwrap();
        assert_eq!((detail.session.title.as_str(), detail.session.bpm), ("Scales", 240));
        assert_eq!(detail.session.markdown_notes, "# Notes");
        assert_eq!(block_on(get_sessions(fx.state())).unwrap().len(), 1);

        // Images are stored in media/ and referenced relative to the vault.
        let png = base64::engine::general_purpose::STANDARD.encode([0x89, b'P', b'N', b'G', 1, 2, 3]);
        let rel = block_on(save_session_image(fx.state(), id.clone(), "chart.png".into(), format!("data:image/png;base64,{png}"))).unwrap();
        assert!(rel.starts_with("media/") && rel.ends_with("_chart.png"), "{rel}");
        assert!(fx.vault().paths.resolve(&rel).unwrap().is_file());
        assert!(block_on(save_session_image(fx.state(), id.clone(), "x.png".into(), "!!".into())).is_err());
        assert!(block_on(save_session_image(fx.state(), id.clone(), "x.png".into(), String::new())).is_err());
        assert!(block_on(save_session_image(fx.state(), "nope".into(), "x.png".into(), png)).is_err());

        block_on(delete_session(fx.state(), id.clone())).unwrap();
        assert!(block_on(get_sessions(fx.state())).unwrap().is_empty());
        assert!(!fx.vault().paths.resolve(&rel).unwrap().exists());
    }

    #[test]
    fn slices_the_raw_take_and_undoes_it() {
        let fx = Fixture::new();
        let session = fx.session_with_take();
        let raw = session.raw_midi_path.clone().unwrap();

        let activity = block_on(get_midi_activity(raw.clone())).unwrap();
        assert!(!activity.blocks.is_empty());
        let notes = block_on(get_midi_notes(raw.clone())).unwrap();
        assert!(!notes.notes.is_empty());
        let segments = block_on(suggest_midi_segments(raw.clone(), None)).unwrap();
        assert_eq!(segments.len(), 2, "{segments:?}");

        // Extract the first 5 s as a fragment.
        let fragment = fx.add_fragment(&session.id);
        assert_eq!(fragment.title, t!("backend.defaults.fragmentTitle"));
        assert_eq!(fragment.explanation, "First bars");
        assert!(Path::new(&fragment.file_path).is_file());
        let detail = block_on(get_session_detail(fx.state(), session.id.clone())).unwrap();
        assert_eq!(detail.session.raw_duration_ms, 20_000);
        assert_eq!(detail.undo_depth, 1);

        // Discard one range, then several at once.
        let bad = block_on(discard_midi_range(fx.state(), session.id.clone(), 2_000, 1_000));
        assert_eq!(bad.unwrap_err(), t!("backend.rangeEndBeforeStart"));
        let s = block_on(discard_midi_range(fx.state(), session.id.clone(), 0, 1_000)).unwrap();
        assert_eq!(s.raw_duration_ms, 19_000);
        assert!(block_on(discard_midi_ranges(fx.state(), session.id.clone(), vec![])).is_err());
        let ranges = vec![TimeRangeDto { start_ms: 0, end_ms: 500 }, TimeRangeDto { start_ms: 1_000, end_ms: 1_500 }];
        let s = block_on(discard_midi_ranges(fx.state(), session.id.clone(), ranges)).unwrap();
        assert_eq!(s.raw_duration_ms, 18_000);

        // Undo walks back: two discards, then the extract (which deletes its fragment).
        assert_eq!(block_on(undo_raw_trim(fx.state(), session.id.clone())).unwrap().session.raw_duration_ms, 19_000);
        assert_eq!(block_on(undo_raw_trim(fx.state(), session.id.clone())).unwrap().session.raw_duration_ms, 20_000);
        let undone = block_on(undo_raw_trim(fx.state(), session.id.clone())).unwrap();
        assert_eq!(undone.session.raw_duration_ms, 25_000);
        assert_eq!(undone.removed_fragment_id.as_deref(), Some(fragment.id.as_str()));
        assert!(block_on(undo_raw_trim(fx.state(), session.id.clone())).is_err());

        let bad = ExtractFragmentReq { session_id: session.id.clone(), start_ms: 5, end_ms: 5, title: String::new(), explanation: String::new(), piece_id: None, passage: String::new() };
        assert!(block_on(extract_midi_fragment(fx.state(), bad)).is_err());
    }

    #[test]
    fn refuses_to_slice_a_session_that_is_recording() {
        let fx = Fixture::new();
        let session = fx.session_with_take();
        fx.state().set_recording_session(Some(session.id.clone()));
        let busy = t!("backend.sessionIsRecording");
        assert_eq!(block_on(discard_midi_range(fx.state(), session.id.clone(), 0, 1_000)).unwrap_err(), busy);
        assert_eq!(block_on(undo_raw_trim(fx.state(), session.id.clone())).unwrap_err(), busy);
        assert_eq!(block_on(delete_session(fx.state(), session.id.clone())).unwrap_err(), busy);
        fx.state().set_recording_session(None);

        let empty = block_on(create_session(fx.state(), "Empty".into(), 90)).unwrap();
        assert_eq!(block_on(discard_midi_range(fx.state(), empty.session.id, 0, 1_000)).unwrap_err(), t!("backend.noRawTrack"));
    }

    #[test]
    fn fragments_and_comments() {
        let fx = Fixture::new();
        let session = fx.session_with_take();
        let fragment = fx.add_fragment(&session.id);

        block_on(update_fragment_meta(fx.state(), fragment.id.clone(), " Intro ".into(), "slow".into())).unwrap();
        assert!(block_on(add_timeline_comment(fx.state(), fragment.id.clone(), 100, "  ".into())).is_err());
        let comment = block_on(add_timeline_comment(fx.state(), fragment.id.clone(), 1_500, " Rushed ".into())).unwrap();
        assert_eq!((comment.content.as_str(), comment.timestamp_ms), ("Rushed", 1_500));
        let detail = block_on(get_session_detail(fx.state(), session.id.clone())).unwrap();
        assert_eq!(detail.fragments[0].title, "Intro");
        assert_eq!(detail.fragments[0].comments.len(), 1);

        block_on(delete_timeline_comment(fx.state(), comment.id)).unwrap();
        block_on(delete_fragment(fx.state(), fragment.id.clone())).unwrap();
        assert!(!Path::new(&fragment.file_path).exists());
        assert!(block_on(get_session_detail(fx.state(), session.id)).unwrap().fragments.is_empty());
    }

    #[test]
    fn repertoire() {
        let fx = Fixture::new();
        let session = fx.session_with_take();
        let fragment = fx.add_fragment(&session.id);

        let untitled = block_on(create_piece(fx.state(), " ".into(), " Anon ".into())).unwrap();
        assert_eq!(untitled.title, t!("backend.defaults.pieceTitle"));
        assert_eq!(untitled.composer, "Anon");
        let piece = block_on(create_piece(fx.state(), "Nocturne".into(), "Chopin".into())).unwrap();
        let updated = block_on(update_piece(fx.state(), piece.id.clone(), " Nocturne op. 9 ".into(), "Chopin".into(), "left hand".into(), false)).unwrap();
        assert_eq!(updated.title, "Nocturne op. 9");

        let filed = block_on(assign_fragment_piece(fx.state(), fragment.id.clone(), Some(piece.id.clone()), "Bars 1-4".into())).unwrap();
        assert_eq!((filed.piece_id.as_deref(), filed.passage.as_str()), (Some(piece.id.as_str()), "Bars 1-4"));
        let detail = block_on(get_piece_detail(fx.state(), piece.id.clone())).unwrap();
        assert_eq!(detail.takes.len(), 1);
        let pieces = block_on(get_pieces(fx.state())).unwrap();
        assert_eq!(pieces.iter().find(|p| p.piece.id == piece.id).unwrap().passages, ["Bars 1-4"]);

        // Without a piece the passage is dropped.
        let loose = block_on(assign_fragment_piece(fx.state(), fragment.id.clone(), Some(String::new()), "ignored".into())).unwrap();
        assert_eq!((loose.piece_id, loose.passage.as_str()), (None, ""));

        block_on(delete_piece(fx.state(), untitled.id)).unwrap();
        assert_eq!(block_on(get_pieces(fx.state())).unwrap().len(), 1);
    }

    #[test]
    fn score_pdf_is_written_with_its_extension_and_only_if_it_is_a_pdf() {
        let fx = Fixture::new();
        let pdf = base64::engine::general_purpose::STANDARD.encode(b"%PDF-1.7\n%fake body\n%%EOF");

        let written = block_on(export_score_pdf(fx.path("sheet"), pdf.clone())).unwrap();
        assert!(written.ends_with("sheet.pdf"));
        assert_eq!(std::fs::read(&written).unwrap(), b"%PDF-1.7\n%fake body\n%%EOF");

        // An existing extension is kept, a data URL prefix is tolerated, and a second write replaces the file.
        let again = block_on(export_score_pdf(fx.path("other.PDF"), format!("data:application/pdf;base64,{pdf}"))).unwrap();
        assert!(again.ends_with("other.PDF"));
        assert!(block_on(export_score_pdf(written.clone(), pdf)).is_ok());

        // Anything that is not a PDF is refused and nothing is written.
        let png = base64::engine::general_purpose::STANDARD.encode([0x89, b'P', b'N', b'G']);
        assert_eq!(block_on(export_score_pdf(fx.path("bad"), png)).unwrap_err(), t!("backend.export.pdfInvalid"));
        assert!(!Path::new(&fx.path("bad.pdf")).exists());
        assert!(block_on(export_score_pdf(fx.path("bad2"), "***".into())).is_err());
        // No temporary file is left behind.
        let leftovers = std::fs::read_dir(&fx.root).unwrap().filter_map(Result::ok).filter(|e| e.file_name().to_string_lossy().contains(".tmp")).count();
        assert_eq!(leftovers, 0);
    }

    #[test]
    fn compositions_play_and_export() {
        let fx = Fixture::new();
        let session = fx.session_with_take();
        let fragment = fx.add_fragment(&session.id);

        let empty = block_on(create_composition(fx.state(), "  ".into())).unwrap();
        assert_eq!(empty.title, t!("backend.defaults.compositionTitle"));
        assert_eq!(empty.tracks.len(), 1);
        let export_err = block_on(export_composition_midi(fx.state(), empty.id.clone(), fx.path("x.mid")));
        assert_eq!(export_err.unwrap_err(), t!("backend.export.emptyComposition"));

        let mut doc = composition_with(empty, &fragment);
        doc.title = String::new();
        let saved = block_on(save_composition(fx.state(), doc)).unwrap();
        assert_eq!(saved.title, t!("backend.defaults.compositionTitle"));
        assert_eq!(saved.tracks[0].clips[0].fragment_file_path, fragment.file_path);
        assert_eq!(block_on(get_composition(fx.state(), saved.id.clone())).unwrap().tracks[0].clips.len(), 1);
        assert_eq!(block_on(get_compositions(fx.state())).unwrap()[0].clip_count, 1);
        assert_eq!(block_on(get_library_fragments(fx.state())).unwrap().len(), 1);
        assert_eq!(block_on(count_composition_uses(fx.state(), vec![fragment.id.clone()], None)).unwrap(), 1);
        assert_eq!(block_on(count_composition_uses(fx.state(), vec![], Some(session.id.clone()))).unwrap(), 1);

        // Playing it, then saving a new version, keeps it loaded under its key.
        block_on(play_composition(fx.state(), saved.id.clone(), 0)).unwrap();
        let key = composition::playback_key(&saved.id);
        assert_eq!(fx.state().audio.active_key(), Some(key.clone()));
        let mix = vec![TrackMixDto { volume: 80, muted: false, solo: true }];
        block_on(set_composition_mix(fx.state(), saved.id.clone(), mix.clone())).unwrap();
        block_on(set_composition_mix(fx.state(), "other".into(), mix)).unwrap();
        let mut next = saved.clone();
        next.tracks[0].clips[0].transpose = 2;
        assert_eq!(block_on(save_composition(fx.state(), next)).unwrap().tracks[0].clips[0].transpose, 2);
        assert_eq!(fx.state().audio.active_key(), Some(key));

        let mid = block_on(export_composition_midi(fx.state(), saved.id.clone(), fx.path("song"))).unwrap();
        assert!(mid.ends_with("song.mid") && Path::new(&mid).is_file());
        let wav = block_on(export_composition_audio(fx.state(), saved.id.clone(), fx.path("song.wav"))).unwrap();
        assert!(std::fs::metadata(&wav).unwrap().len() > 44);

        block_on(delete_composition(fx.state(), saved.id.clone())).unwrap();
        assert!(block_on(get_compositions(fx.state())).unwrap().iter().all(|c| c.id != saved.id));
    }

    fn score_note(id: &str, tick: u32, key: u8) -> ScoreNoteDto {
        ScoreNoteDto { id: id.into(), tick, duration_ticks: 480, key, accidental: None, tie: false, arpeggio: false, voice: 0 }
    }

    #[test]
    fn a_score_is_exported_to_wav_as_it_is_in_the_editor() {
        let fx = Fixture::new();
        let mut doc = block_on(create_score(fx.state(), "Etude".into())).unwrap();
        // Never saved: the notes come with the call, not from the vault.
        doc.treble = vec![score_note("a", 0, 72)];

        let written = block_on(export_score_audio(fx.state(), doc.clone(), fx.path("etude"))).unwrap();
        assert!(written.ends_with("etude.wav"));
        let bytes = std::fs::read(&written).unwrap();
        assert!(bytes.starts_with(b"RIFF") && bytes.len() > 44);

        // An invalid score is refused and nothing is written.
        doc.treble = vec![score_note("a", 0, 72), score_note("b", 240, 74)];
        assert!(block_on(export_score_audio(fx.state(), doc, fx.path("bad.wav"))).is_err());
        assert!(!Path::new(&fx.path("bad.wav")).exists());
    }

    #[test]
    fn scores_join_the_repertoire_and_pieces_are_grouped_in_collections() {
        let fx = Fixture::new();
        let score = block_on(create_score(fx.state(), "Etude".into())).unwrap();
        let piece = block_on(create_piece(fx.state(), "Etude".into(), String::new())).unwrap();

        // An empty id takes the score out, like for fragments.
        let filed = block_on(assign_score_piece(fx.state(), score.id.clone(), Some(piece.id.clone()))).unwrap();
        assert_eq!(filed.piece_id.as_deref(), Some(piece.id.as_str()));
        assert_eq!(block_on(get_piece_detail(fx.state(), piece.id.clone())).unwrap().scores.len(), 1);
        assert_eq!(block_on(get_pieces(fx.state())).unwrap()[0].score_count, 1);
        assert_eq!(block_on(assign_score_piece(fx.state(), score.id.clone(), Some(String::new()))).unwrap().piece_id, None);
        assert!(block_on(assign_score_piece(fx.state(), score.id.clone(), Some("nope".into()))).is_err());

        // A blank name gets the default one; a piece can be in several collections.
        let unnamed = block_on(create_collection(fx.state(), "  ".into())).unwrap();
        assert_eq!(unnamed.name, t!("backend.defaults.collectionName"));
        let grade = block_on(create_collection(fx.state(), " Grade 3 ".into())).unwrap();
        assert_eq!(grade.name, "Grade 3");
        let all = block_on(set_piece_collections(fx.state(), piece.id.clone(), vec![unnamed.id.clone(), grade.id.clone()])).unwrap();
        assert!(all.iter().all(|c| c.piece_ids == [piece.id.clone()]));
        let renamed = block_on(rename_collection(fx.state(), grade.id.clone(), "".into())).unwrap();
        assert_eq!(renamed.name, t!("backend.defaults.collectionName"));

        // Deleting a collection keeps its pieces.
        block_on(delete_collection(fx.state(), grade.id)).unwrap();
        assert_eq!(block_on(get_collections(fx.state())).unwrap().len(), 1);
        assert_eq!(block_on(get_pieces(fx.state())).unwrap().len(), 1);
    }

    #[test]
    fn scores_are_saved_as_fragments_played_and_deleted() {
        let fx = Fixture::new();
        let created = block_on(create_score(fx.state(), "  ".into())).unwrap();
        assert_eq!(created.title, t!("backend.defaults.scoreTitle"));
        assert_eq!(block_on(get_scores(fx.state())).unwrap().len(), 1);

        // Without notes it only stores the notation: no fragment, no file.
        let mut doc = created.clone();
        doc.title = String::new();
        let empty = block_on(save_score(fx.state(), doc.clone())).unwrap();
        assert_eq!((empty.title.as_str(), empty.fragment_id.clone()), (t!("backend.defaults.scoreTitle").as_str(), None));
        assert!(block_on(get_library_fragments(fx.state())).unwrap().is_empty());

        // An invalid score is refused and changes nothing.
        let mut bad = created.clone();
        bad.treble = vec![score_note("a", 0, 60), ScoreNoteDto { duration_ticks: 960, ..score_note("b", 0, 62) }];
        let err = block_on(save_score(fx.state(), bad.clone())).unwrap_err();
        assert_eq!(err, t!("backend.scores.issue.overlap"));
        assert!(block_on(play_score(fx.state(), bad, 0)).is_err());
        assert!(block_on(get_library_fragments(fx.state())).unwrap().is_empty());

        // With notes it writes the fragment's MIDI and shows up in the library.
        let mut doc = created.clone();
        doc.bpm = 120;
        doc.treble = vec![score_note("a", 0, 60), score_note("b", 480, 64)];
        doc.bass = vec![ScoreNoteDto { duration_ticks: 1920, ..score_note("c", 0, 36) }];
        let saved = block_on(save_score(fx.state(), doc.clone())).unwrap();
        let fragment_id = saved.fragment_id.clone().expect("a fragment");
        let file = fx.vault().paths.fragment_file(&fragment_id);
        assert!(file.is_file());
        let (events, ms) = midi_slicer::read_timed_events(&file).unwrap();
        assert_eq!((events.iter().filter(|e| e.bytes[0] == 0x90).count(), ms), (3, 8_000));
        let library = block_on(get_library_fragments(fx.state())).unwrap();
        assert_eq!(library.len(), 1);
        assert_eq!((library[0].id.as_str(), library[0].score_id.as_deref()), (fragment_id.as_str(), Some(saved.id.as_str())));
        assert!(block_on(get_sessions(fx.state())).unwrap().is_empty(), "the scores session is hidden");

        // Saving again keeps the fragment id and the file.
        doc.bars = 2;
        let again = block_on(save_score(fx.state(), doc.clone())).unwrap();
        assert_eq!(again.fragment_id, saved.fragment_id);
        assert_eq!(midi_slicer::read_timed_events(&file).unwrap().1, 4_000);

        // Playing the score as it is in the editor, and swapping the notes while it plays.
        block_on(play_score(fx.state(), doc.clone(), 0)).unwrap();
        let key = score::playback_key(&saved.id);
        assert_eq!(fx.state().audio.active_key(), Some(key.clone()));
        doc.treble.push(score_note("d", 960, 67));
        block_on(update_score_playback(fx.state(), doc.clone())).unwrap();
        assert_eq!(fx.state().audio.active_key(), Some(key));
        // A score that is not the loaded one is left alone.
        let mut other = doc.clone();
        other.id = "other".into();
        block_on(update_score_playback(fx.state(), other)).unwrap();
        block_on(preview_note(fx.state(), 60)).unwrap();
        assert_eq!(fx.state().audio.active_key(), Some(score::note_key(60)));

        // A composition can use it, and deleting the score removes the clips and the file.
        let composition = block_on(create_composition(fx.state(), "Song".into())).unwrap();
        let mut song = composition.clone();
        song.tracks[0].clips.push(CompositionClipDto {
            id: String::new(),
            fragment_id: fragment_id.clone(),
            start_ms: 0,
            trim_start_ms: 0,
            length_ms: 4_000,
            repeats: 1,
            transpose: 0,
            rate_pct: 100,
            fragment_title: String::new(),
            fragment_file_path: String::new(),
            fragment_duration_ms: 0,
            fragment_bpm: 0,
            fragment_score_id: None,
        });
        let song = block_on(save_composition(fx.state(), song)).unwrap();
        assert_eq!(song.tracks[0].clips[0].fragment_score_id.as_deref(), Some(saved.id.as_str()));
        assert_eq!(song.tracks[0].clips[0].fragment_bpm, 120);
        assert_eq!(block_on(count_composition_uses(fx.state(), vec![fragment_id.clone()], None)).unwrap(), 1);
        block_on(play_score(fx.state(), doc, 0)).unwrap();
        block_on(delete_score(fx.state(), saved.id.clone())).unwrap();
        assert!(!file.exists());
        assert!(block_on(get_score(fx.state(), saved.id)).is_err());
        assert!(block_on(get_composition(fx.state(), song.id)).unwrap().tracks[0].clips.is_empty());
    }

    #[test]
    fn a_melody_made_from_a_score_carries_its_notation() {
        let fx = Fixture::new();
        let created = block_on(create_score(fx.state(), "Etude".into())).unwrap();
        let mut doc = created.clone();
        doc.treble = vec![score_note("a", 0, 60), score_note("b", 480, 64)];
        doc.pickup_ticks = 0;
        let saved = block_on(save_score(fx.state(), doc)).unwrap();
        let fragment_id = saved.fragment_id.clone().unwrap();

        let melody = block_on(create_melody_from_fragment(fx.state(), fragment_id.clone(), None)).unwrap();
        let detail = block_on(get_melody_detail(fx.state(), melody.id.clone())).unwrap();
        let score = detail.score.expect("the notation");
        assert_eq!((score.id.as_str(), score.treble.len()), (saved.id.as_str(), 2));
        assert_eq!(detail.notes.len(), 2);

        // A later edit of the score does not change the melody's copy.
        let mut edited = saved.clone();
        edited.treble.push(score_note("c", 960, 67));
        block_on(save_score(fx.state(), edited)).unwrap();
        assert_eq!(block_on(get_melody_detail(fx.state(), melody.id.clone())).unwrap().score.unwrap().treble.len(), 2);

        // A melody of a recorded fragment has none.
        let session = fx.session_with_take();
        let recorded = fx.add_fragment(&session.id);
        let plain = block_on(create_melody_from_fragment(fx.state(), recorded.id, None)).unwrap();
        assert!(block_on(get_melody_detail(fx.state(), plain.id)).unwrap().score.is_none());
    }

    #[test]
    fn a_melody_made_before_copies_were_kept_uses_the_score_its_fragment_belongs_to() {
        let fx = Fixture::new();
        let created = block_on(create_score(fx.state(), "Etude".into())).unwrap();
        let mut doc = created;
        doc.treble = vec![score_note("a", 0, 60)];
        let saved = block_on(save_score(fx.state(), doc)).unwrap();
        let melody = block_on(create_melody_from_fragment(fx.state(), saved.fragment_id.clone().unwrap(), None)).unwrap();
        fx.vault().db.execute_for_tests("UPDATE melodies SET score_json = NULL");
        let detail = block_on(get_melody_detail(fx.state(), melody.id)).unwrap();
        assert_eq!(detail.score.map(|s| s.id), Some(saved.id));
    }

    #[test]
    fn playback_commands() {
        let fx = Fixture::new();
        let session = fx.session_with_take();
        let raw = session.raw_midi_path.unwrap();

        block_on(play_midi_file(fx.state(), raw.clone(), 1_000)).unwrap();
        assert_eq!(fx.state().audio.active_key().as_deref(), Some(raw.as_str()));
        block_on(set_playback_loop(fx.state(), Some(2_000), Some(4_000))).unwrap();
        block_on(set_playback_loop(fx.state(), None, None)).unwrap();
        assert_eq!(block_on(set_playback_rate(fx.state(), 0.1)).unwrap(), fx.state().audio.playback_rate());
        block_on(seek_midi_playback(fx.state(), 3_000)).unwrap();
        block_on(pause_midi_playback(fx.state())).unwrap();
        block_on(stop_midi_playback(fx.state())).unwrap();
        assert!(block_on(play_midi_file(fx.state(), fx.path("missing.mid"), 0)).is_err());

        let wav = block_on(export_audio(fx.state(), raw, fx.path("take"))).unwrap();
        assert!(wav.ends_with("take.wav") && Path::new(&wav).is_file());

        block_on(preview_instrument(fx.state(), 200)).unwrap();
        assert_eq!(fx.state().audio.active_key(), Some(composition::preview_key(127)));
        assert_eq!(block_on(get_soundfont_programs(fx.state())).unwrap(), [0]);
    }

    #[test]
    fn practice_stats_and_goal() {
        let fx = Fixture::new();
        let session = fx.session_with_take();
        fx.vault().db.add_practice_entry(&session.id, 90_000).unwrap();
        let today = chrono::Local::now().format("%Y-%m-%d").to_string();

        let stats = block_on(get_practice_stats(fx.state(), "2000-01-01".into(), today.clone())).unwrap();
        assert_eq!(stats.weekly_goal_minutes, 0);
        assert_eq!(stats.days.iter().map(|d| d.duration_ms).sum::<u64>(), 90_000);
        assert!(block_on(get_practice_stats(fx.state(), "yesterday".into(), today.clone())).is_err());

        assert_eq!(block_on(set_weekly_goal(fx.state(), 99_999)).unwrap(), MAX_WEEKLY_GOAL_MINUTES);
        assert_eq!(block_on(set_weekly_goal(fx.state(), 150)).unwrap(), 150);
        assert_eq!(block_on(get_practice_stats(fx.state(), today.clone(), today)).unwrap().weekly_goal_minutes, 150);
    }

    #[test]
    fn records_with_the_simulator() {
        let fx = Fixture::new();
        let session = block_on(create_session(fx.state(), "Live".into(), 120)).unwrap().session;
        assert!(!block_on(list_midi_ports()).unwrap().is_empty());
        assert_eq!(block_on(stop_recording(fx.state(), session.id.clone())).unwrap_err(), t!("backend.recorder.notRunning"));

        block_on(start_recording(fx.state(), session.id.clone(), midi_recorder::SIMULATOR_PORT_ID.into(), 400, true, false)).unwrap();
        let again = block_on(start_recording(fx.state(), session.id.clone(), midi_recorder::SIMULATOR_PORT_ID.into(), 120, false, false));
        assert_eq!(again.unwrap_err(), t!("backend.recorder.alreadyRunning"));
        block_on(update_live_recording_settings(fx.state(), 90, false, false)).unwrap();
        assert_eq!(block_on(stop_recording(fx.state(), "other".into())).unwrap_err(), t!("backend.recorder.otherSession"));
        assert!(fx.state().close_vault().is_err(), "a recording keeps the vault open");

        std::thread::sleep(std::time::Duration::from_millis(600));
        let recorded = block_on(stop_recording(fx.state(), session.id.clone())).unwrap();
        assert!(recorded.raw_duration_ms >= 500, "{}", recorded.raw_duration_ms);
        assert!(Path::new(recorded.raw_midi_path.as_deref().unwrap()).is_file());
        assert!(fx.state().recording_session().is_none());
    }

    #[test]
    fn soundfont_and_language_info() {
        let fx = Fixture::new();
        let info = block_on(get_soundfont_info(fx.state())).unwrap();
        assert!(info.candidates.iter().any(|c| c.is_builtin));
        assert!(!info.loading);

        assert_eq!(block_on(set_soundfont(fx.state(), fx.path("piano.sf3"))).unwrap_err(), t!("backend.soundfont.invalidFile"));
        let copy = fx.root.join("copy.sf2");
        std::fs::copy(&info.current_path, &copy).unwrap();
        let info = block_on(set_soundfont(fx.state(), copy.to_string_lossy().into_owned())).unwrap();
        assert_eq!(info.current_path, copy.to_string_lossy());
        assert_eq!(fx.state().config.lock().unwrap().soundfont_path.as_deref(), Some(info.current_path.as_str()));

        fx.state().soundfont.lock().unwrap().loading = true;
        assert_eq!(block_on(set_soundfont(fx.state(), info.current_path)).unwrap_err(), t!("backend.soundfont.busy"));

        let language = block_on(get_language(fx.state())).unwrap();
        assert_eq!(language.preference, None);
        assert!(!language.effective.is_empty() && !language.system.is_empty());
    }
}
