// First, so the `t!` macro is available in the other modules.
#[macro_use]
pub mod i18n;
#[cfg(target_os = "android")]
pub mod android_midi;
pub mod audio_engine;
pub mod challenge;
pub mod commands;
pub mod composition;
pub mod db;
pub mod midi_notes;
pub mod midi_recorder;
pub mod midi_slicer;
pub mod models;
pub mod paths;
pub mod raw_history;
pub mod score;
pub mod sf2_builder;
pub mod soundfont;
pub mod starter_melodies;
pub mod vault;
pub mod wav;

use std::path::Path;
use std::sync::{Arc, Mutex, RwLock};

use tauri::{Emitter, Manager};

use crate::audio_engine::{AudioEngine, ProgressEmitter};
use crate::commands::{AppState, SoundfontState};
use crate::midi_recorder::MidiRecorder;
use crate::models::PlaybackProgress;
use crate::paths::AppDirs;
use crate::vault::AppConfig;

pub const EVENT_PLAYBACK_PROGRESS: &str = "playback-progress";
pub const EVENT_CHALLENGE_NOTE: &str = "challenge-note";
pub const EVENT_CHALLENGE_PROGRESS: &str = "challenge-progress";
pub const EVENT_CHALLENGE_FINISHED: &str = "challenge-finished";

/// Machine-level directories. Android has no `$HOME`: the config and the built-in SoundFont live
/// in the app's private storage.
#[cfg(target_os = "android")]
fn app_dirs(app: &tauri::AppHandle) -> Result<AppDirs, String> {
    let resolver = app.path();
    let data = resolver.app_data_dir().map_err(|e| e.to_string())?;
    let config = resolver.app_config_dir().map_err(|e| e.to_string())?;
    Ok(AppDirs::new(data, config))
}

#[cfg(not(target_os = "android"))]
fn app_dirs(_app: &tauri::AppHandle) -> Result<AppDirs, String> {
    Ok(AppDirs::default_location())
}

/// Android has no folder picker the vault can use (`content://` URIs are not paths), so there is
/// a single vault in the app's external files directory (`Android/data/<id>/files/Documents/vault`),
/// which the computer sees over USB/MTP and which needs no permission. If that directory is not
/// usable it falls back to the private one.
#[cfg(target_os = "android")]
fn android_vault_dir(app: &tauri::AppHandle) -> Result<std::path::PathBuf, String> {
    let resolver = app.path();
    match resolver.document_dir() {
        Ok(docs) => {
            let dir = docs.join("vault");
            match std::fs::create_dir_all(&dir) {
                Ok(()) => return Ok(dir),
                Err(e) => log::warn!("Could not create {}: {e}", dir.display()),
            }
        }
        Err(e) => log::warn!("The external files directory is not available: {e}"),
    }
    log::warn!("The vault stays in private storage");
    Ok(resolver.app_data_dir().map_err(|e| e.to_string())?.join("vault"))
}

/// Builds the application state: directories, SoundFont, audio and the last open vault.
fn init_state(app: &tauri::AppHandle) -> Result<AppState, String> {
    let dirs = app_dirs(app)?;
    dirs.ensure_dirs()?;

    // The SoundFont is generated locally if missing: the app never depends on downloads.
    let sf2 = match sf2_builder::ensure_soundfont(&dirs.sf2_file) {
        Ok(p) => p,
        Err(e) => {
            log::error!("Could not prepare the SoundFont: {e}");
            dirs.sf2_file.clone()
        }
    };

    let handle = app.clone();
    let progress: ProgressEmitter = Arc::new(move |p: PlaybackProgress| {
        let _ = handle.emit(EVENT_PLAYBACK_PROGRESS, p);
    });
    let audio = Arc::new(AudioEngine::new(&sf2, progress));
    if !audio.output_available() {
        log::warn!("No audio device: the engine runs in null output mode");
    }

    let config = AppConfig::load(&dirs.config_file);
    // Before reopening the vault, so its warnings already come out in the chosen language.
    i18n::set_language(i18n::resolve(config.language.as_deref()));
    #[cfg(not(target_os = "android"))]
    let last_vault = config.current_vault.clone();
    #[cfg(target_os = "android")]
    let last_vault = {
        let dir = android_vault_dir(app)?;
        if !dir.join(paths::VAULT_MARKER_DIR).is_dir() {
            vault::create_vault(&dir)?;
        }
        Some(dir.to_string_lossy().into_owned())
    };
    let state = AppState {
        dirs,
        config: Mutex::new(config),
        vault: RwLock::new(None),
        recorder: MidiRecorder::new(),
        audio: audio.clone(),
        recording_session: Mutex::new(None),
        soundfont: Arc::new(Mutex::new(SoundfontState { current: sf2.clone(), loading: false })),
        challenge: Mutex::new(None),
    };

    // Reopens the last vault. If it is not available or seems open on another computer, the app
    // starts without a vault and the frontend shows the welcome screen.
    if let Some(last) = last_vault {
        match commands::activate_vault(app, &state, Path::new(&last), false) {
            Ok(r) if r.opened => {}
            Ok(r) => log::warn!("{}", r.lock_warning.unwrap_or_default()),
            Err(e) => log::warn!("Could not open the last vault: {e}"),
        }
    }

    // The engine starts instantly with the built-in piano; the preferred SoundFont (e.g. the
    // system's FluidR3_GM.sf2, with real piano samples) loads in the background.
    let saved = state.config.lock().unwrap_or_else(|p| p.into_inner()).soundfont_path.clone();
    let preferred = soundfont::preferred(&state.dirs, saved.as_deref());
    if preferred != sf2 {
        commands::load_soundfont_in_background(audio, state.soundfont.clone(), preferred);
    }

    Ok(state)
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let builder = tauri::Builder::default();
    #[cfg(target_os = "android")]
    let builder = builder.plugin(tauri_plugin_android_midi::init());
    builder
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_fs::init())
        .plugin(
            tauri_plugin_log::Builder::default()
                .level(if cfg!(debug_assertions) { log::LevelFilter::Info } else { log::LevelFilter::Warn })
                .build(),
        )
        .setup(|app| {
            #[cfg(target_os = "android")]
            midi_recorder::set_native_backend(Arc::new(android_midi::AndroidMidiBackend(app.handle().clone())));
            let state = init_state(app.handle())?;
            app.manage(state);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::list_midi_ports,
            commands::start_recording,
            commands::update_live_recording_settings,
            commands::stop_recording,
            commands::get_midi_activity,
            commands::get_midi_notes,
            commands::extract_midi_fragment,
            commands::discard_midi_range,
            commands::discard_midi_ranges,
            commands::suggest_midi_segments,
            commands::undo_raw_trim,
            commands::play_midi_file,
            commands::pause_midi_playback,
            commands::seek_midi_playback,
            commands::stop_midi_playback,
            commands::set_playback_rate,
            commands::set_playback_loop,
            commands::export_audio,
            commands::get_pieces,
            commands::get_piece_detail,
            commands::create_piece,
            commands::update_piece,
            commands::delete_piece,
            commands::assign_fragment_piece,
            commands::assign_score_piece,
            commands::reorder_piece_scores,
            commands::get_collections,
            commands::create_collection,
            commands::rename_collection,
            commands::delete_collection,
            commands::set_piece_collections,
            commands::get_compositions,
            commands::create_composition,
            commands::get_composition,
            commands::save_composition,
            commands::delete_composition,
            commands::get_library_fragments,
            commands::count_composition_uses,
            commands::play_composition,
            commands::set_composition_mix,
            commands::get_soundfont_programs,
            commands::preview_instrument,
            commands::export_composition_audio,
            commands::export_composition_midi,
            commands::export_score_pdf,
            commands::export_score_audio,
            commands::get_practice_stats,
            commands::set_weekly_goal,
            commands::get_sessions,
            commands::get_session_detail,
            commands::create_session,
            commands::update_session,
            commands::delete_session,
            commands::save_session_image,
            commands::update_fragment_meta,
            commands::delete_fragment,
            commands::add_timeline_comment,
            commands::delete_timeline_comment,
            commands::get_melodies,
            commands::get_melody_detail,
            commands::create_melody_from_fragment,
            commands::import_melody,
            commands::rename_melody,
            commands::delete_melody,
            commands::delete_attempt,
            commands::add_starter_melodies,
            commands::get_scores,
            commands::create_score,
            commands::get_score,
            commands::save_score,
            commands::delete_score,
            commands::play_score,
            commands::update_score_playback,
            commands::preview_note,
            commands::start_challenge,
            commands::stop_challenge,
            commands::get_soundfont_info,
            commands::set_soundfont,
            commands::get_vault_info,
            commands::create_vault,
            commands::open_vault,
            commands::import_legacy_data,
            commands::close_vault,
            commands::forget_recent_vault,
            commands::reveal_vault,
            commands::get_language,
            commands::set_language,
            commands::get_app_info,
            commands::open_app_link,
        ])
        .build(tauri::generate_context!())
        .expect("error while running tauri application")
        .run(|app, event| {
            // On exit the vault lock is released so another computer can open it without a warning.
            if let tauri::RunEvent::Exit = event {
                if let Some(state) = app.try_state::<AppState>() {
                    if let Some(v) = state.vault.read().unwrap_or_else(|p| p.into_inner()).as_ref() {
                        v.release_lock();
                    }
                }
            }
        });
}
