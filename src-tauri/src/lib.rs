pub mod capture;
pub mod guard;
pub mod json_store;
pub mod library;
pub mod manifest;
pub mod platform;
pub mod recording_session;
pub mod settings_schema;
pub mod share;
pub mod sources;
pub mod webm_check;
pub mod webm_muxer;

use crate::capture::{ActiveCapture, CaptureConfig};
use crate::guard::{require_role, WindowRole};
use crate::json_store::JsonStore;
use crate::library::{
    date_stamp, finalize_move, is_inside_dir, is_inside_dir_canonical, provision_save_dir,
    read_head, sanitize_name, unique_path, LibraryItem, LibraryManager, RecoveryEntry,
};
use crate::manifest::{is_valid_session_id, Manifest, ManifestStore};
use crate::recording_session::{RecState, RecordingRegistry};
use crate::settings_schema::{apply_patch, sanitize_stored, validate_patch, Settings};
use crate::share::{detect_share_apps, launch_share_app, DiscoveredApp, PublicShareApp};
use crate::sources::CaptureSource;
use crate::webm_check::check_webm;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use tauri::http::{header, Method, Response, StatusCode};
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{
    AppHandle, Emitter, LogicalPosition, LogicalSize, Manager, State, WebviewUrl, WebviewWindow,
    WebviewWindowBuilder, WindowEvent,
};
use tauri_plugin_clipboard_manager::ClipboardExt;
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, ShortcutState};
use tauri_plugin_opener::OpenerExt;

const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

pub struct AppState {
    pub user_data_dir: PathBuf,
    pub tmp_dir: PathBuf,
    pub settings_store: Mutex<JsonStore>,
    pub settings: Mutex<Settings>,
    pub save_dir: Mutex<PathBuf>,
    pub library: Mutex<LibraryManager>,
    pub manifests: ManifestStore,
    pub registry: Mutex<RecordingRegistry>,
    pub active_capture: Mutex<Option<ActiveCapture>>,
    pub pending_source_id: Mutex<Option<String>>,
    pub region_ctx: Mutex<Option<Value>>,
    pub share_cache: Mutex<(Option<Instant>, Vec<DiscoveredApp>)>,
    pub rec_starting: AtomicBool,
    pub rec_active: AtomicBool,
    pub quitting: AtomicBool,
}

struct StartGuard<'a>(&'a AtomicBool);
impl Drop for StartGuard<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

fn resolve_owned_recording(
    lib: &LibraryManager,
    save_dir: &std::path::Path,
    id: &str,
) -> Result<PathBuf, String> {
    let path = lib.resolve_id(id).ok_or("Unknown recording")?;
    if !is_inside_dir_canonical(&path, save_dir) {
        return Err("Invalid recording".into());
    }
    Ok(path)
}

fn is_valid_source_id(id: &str) -> bool {
    if id.len() > 64 {
        return false;
    }
    if let Some(n) = id.strip_prefix("screen:") {
        return !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit());
    }
    if let Some(n) = id.strip_prefix("window:") {
        return !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit());
    }
    false
}

fn is_safe_https_url(url: &str) -> bool {
    if url.len() > 2048 || url.bytes().any(|b| b <= 0x20 || b == 0x7f) {
        return false;
    }
    let Some(rest) = url.get(8..) else {
        return false;
    };
    if !url[..8].eq_ignore_ascii_case("https://") {
        return false;
    }
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    !host.is_empty() && host.contains('.') && !host.contains('@')
}

fn sanitize_region_rect(rect: &Value) -> Option<Value> {
    let obj = rect.as_object()?;
    let x = obj.get("x")?.as_f64()?;
    let y = obj.get("y")?.as_f64()?;
    let w = obj.get("w")?.as_f64()?;
    let h = obj.get("h")?.as_f64()?;
    if !(x.is_finite()
        && y.is_finite()
        && w.is_finite()
        && h.is_finite()
        && x >= 0.0
        && y >= 0.0
        && x <= 16384.0
        && y <= 16384.0
        && w >= 20.0
        && h >= 20.0
        && w <= 16384.0
        && h <= 16384.0)
    {
        return None;
    }
    Some(json!({ "x": x, "y": y, "w": w, "h": h }))
}

impl AppState {
    fn new() -> Self {
        let user_data_dir = platform::user_data_dir();
        let tmp_dir = user_data_dir.join("recordings-tmp");
        let manifest_dir = tmp_dir.join("manifests");
        let _ = fs::create_dir_all(&user_data_dir);
        let _ = fs::create_dir_all(&tmp_dir);

        let default_settings_val = serde_json::to_value(Settings::default()).unwrap();
        let mut settings_store = JsonStore::open(
            user_data_dir.join("settings.json"),
            default_settings_val,
            |v| serde_json::to_value(sanitize_stored(v)).unwrap(),
        );
        let mut settings: Settings =
            serde_json::from_value(settings_store.data.clone()).unwrap_or_default();

        if !settings.theme_migrated {
            settings.theme = "light".into();
            settings.theme_migrated = true;
            settings_store.data = serde_json::to_value(&settings).unwrap();
            settings_store.save();
        }

        let resolved_save_dir = match settings.save_dir.as_deref() {
            Some(cfg_dir) if provision_save_dir(std::path::Path::new(cfg_dir)).is_ok() => {
                PathBuf::from(cfg_dir)
            }
            _ => {
                let def = platform::default_save_dir();
                let _ = fs::create_dir_all(&def);
                if settings.save_dir.is_none() {
                    settings.save_dir = Some(def.to_string_lossy().to_string());
                    settings_store.data = serde_json::to_value(&settings).unwrap();
                    settings_store.save();
                }
                def
            }
        };

        let library = LibraryManager::open(&user_data_dir);
        let manifests = ManifestStore::new(manifest_dir);

        Self {
            user_data_dir,
            tmp_dir,
            settings_store: Mutex::new(settings_store),
            settings: Mutex::new(settings),
            save_dir: Mutex::new(resolved_save_dir),
            library: Mutex::new(library),
            manifests,
            registry: Mutex::new(RecordingRegistry::default()),
            active_capture: Mutex::new(None),
            pending_source_id: Mutex::new(None),
            region_ctx: Mutex::new(None),
            share_cache: Mutex::new((None, Vec::new())),
            rec_starting: AtomicBool::new(false),
            rec_active: AtomicBool::new(false),
            quitting: AtomicBool::new(false),
        }
    }

    fn current_save_dir(&self) -> PathBuf {
        self.save_dir.lock().unwrap().clone()
    }
}

fn emit_to_main<S: Serialize + Clone>(app: &AppHandle, event: &str, payload: S) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.emit(event, payload);
    }
}

fn show_main_window(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
    }
}

fn rebuild_tray_menu(app: &AppHandle, rec_active: bool) {
    let Some(tray) = app.tray_by_id("main-tray") else {
        return;
    };
    let status_lbl = if rec_active {
        "⏺ Recording…"
    } else {
        "Rekzora — Ready"
    };
    let Ok(status) = MenuItem::with_id(app, "tray_status", status_lbl, false, None::<&str>) else {
        return;
    };
    let Ok(sep1) = PredefinedMenuItem::separator(app) else {
        return;
    };
    let Ok(open) = MenuItem::with_id(app, "tray_open", "Open Rekzora", true, None::<&str>) else {
        return;
    };
    let Ok(folder) = MenuItem::with_id(
        app,
        "tray_folder",
        "Open Recordings Folder",
        true,
        None::<&str>,
    ) else {
        return;
    };
    let Ok(sep2) = PredefinedMenuItem::separator(app) else {
        return;
    };
    let Ok(quit) = MenuItem::with_id(app, "tray_quit", "Quit Rekzora", true, None::<&str>) else {
        return;
    };
    if let Ok(menu) = Menu::with_items(app, &[&status, &sep1, &open, &folder, &sep2, &quit]) {
        let _ = tray.set_menu(Some(menu));
    }
    let _ = tray.set_tooltip(Some(if rec_active {
        "Rekzora — Recording"
    } else {
        "Rekzora — Ready"
    }));
}

fn register_hotkeys(app: &AppHandle, state: &AppState) {
    let _ = app.global_shortcut().unregister_all();
    let (toggle, pause) = {
        let s = state.settings.lock().unwrap();
        (s.hotkey_toggle.clone(), s.hotkey_pause.clone())
    };
    let mut status = Vec::new();
    for (key_str, action_name) in [(&toggle, "hotkey-toggle"), (&pause, "hotkey-pause")] {
        if key_str.is_empty() {
            continue;
        }
        let action_owned = action_name.to_string();
        let res =
            app.global_shortcut()
                .on_shortcut(key_str.as_str(), move |app_h, _shortcut, ev| {
                    if ev.state == ShortcutState::Pressed {
                        emit_to_main(app_h, "recorder:action", json!({ "action": action_owned }));
                    }
                });
        status.push(json!({ "key": key_str, "ok": res.is_ok() }));
    }
    if status.iter().any(|s| s["ok"] == false) {
        emit_to_main(
            app,
            "recorder:action",
            json!({ "action": "hotkeys-status", "status": status }),
        );
    }
}

/* ==================== IPC Commands ==================== */

#[tauri::command]
fn settings_get(window: WebviewWindow, state: State<'_, AppState>) -> Result<Value, String> {
    require_role(window.label(), &[WindowRole::Main])?;
    let s = state.settings.lock().unwrap();
    let mut v = serde_json::to_value(&*s).map_err(|e| e.to_string())?;
    if let Some(obj) = v.as_object_mut() {
        obj.insert("appVersion".into(), Value::String(APP_VERSION.into()));
    }
    Ok(v)
}

#[tauri::command]
fn settings_set(
    window: WebviewWindow,
    app: AppHandle,
    state: State<'_, AppState>,
    patch: Value,
) -> Result<Value, String> {
    require_role(window.label(), &[WindowRole::Main])?;
    let mut check = validate_patch(&patch);
    let mut err_msg: Option<String> = None;

    if check.ok {
        if let Some(sd_val) = check.data.get("saveDir").cloned() {
            if let Some(dir_str) = sd_val.as_str() {
                let pb = PathBuf::from(dir_str);
                if provision_save_dir(&pb).is_err() {
                    check.data.remove("saveDir");
                    err_msg = Some(
                        "That folder is not writable — the recordings folder was not changed."
                            .into(),
                    );
                } else {
                    *state.save_dir.lock().unwrap() = pb;
                }
            }
        }
        let hotkey_changed =
            check.data.contains_key("hotkeyToggle") || check.data.contains_key("hotkeyPause");
        if hotkey_changed {
            let s = state.settings.lock().unwrap();
            let next_toggle = check
                .data
                .get("hotkeyToggle")
                .and_then(|v| v.as_str())
                .unwrap_or(&s.hotkey_toggle);
            let next_pause = check
                .data
                .get("hotkeyPause")
                .and_then(|v| v.as_str())
                .unwrap_or(&s.hotkey_pause);
            if next_toggle == next_pause {
                check.data.remove("hotkeyToggle");
                check.data.remove("hotkeyPause");
                err_msg =
                    Some("Start/stop and pause/resume shortcuts must be different keys.".into());
            }
        }
        let apply_hotkeys =
            check.data.contains_key("hotkeyToggle") || check.data.contains_key("hotkeyPause");
        if !check.data.is_empty() {
            let mut s = state.settings.lock().unwrap();
            apply_patch(&mut s, &check.data);
            let mut store = state.settings_store.lock().unwrap();
            store.data = serde_json::to_value(&*s).unwrap();
            if !store.save() && err_msg.is_none() {
                err_msg = Some("Could not save settings to disk.".into());
            }
        }
        if apply_hotkeys {
            register_hotkeys(&app, &state);
        }
    }

    let s = state.settings.lock().unwrap();
    let mut v = serde_json::to_value(&*s).map_err(|e| e.to_string())?;
    if let Some(obj) = v.as_object_mut() {
        obj.insert("appVersion".into(), Value::String(APP_VERSION.into()));
        if let Some(e) = err_msg {
            obj.insert("error".into(), Value::String(e));
        }
    }
    Ok(v)
}

#[tauri::command]
async fn sources_get(window: WebviewWindow) -> Result<Vec<CaptureSource>, String> {
    require_role(window.label(), &[WindowRole::Main])?;
    tokio::task::spawn_blocking(sources::list_sources)
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
fn capture_select_source(
    window: WebviewWindow,
    state: State<'_, AppState>,
    source_id: String,
) -> Result<bool, String> {
    require_role(window.label(), &[WindowRole::Main])?;
    if !is_valid_source_id(&source_id) {
        return Err("Invalid capture source identifier".into());
    }
    *state.pending_source_id.lock().unwrap() = Some(source_id);
    Ok(true)
}

#[tauri::command]
async fn screen_primary_fast(window: WebviewWindow) -> Result<Option<CaptureSource>, String> {
    require_role(window.label(), &[WindowRole::Main])?;
    tokio::task::spawn_blocking(sources::primary_screen_fast)
        .await
        .map_err(|e| e.to_string())
}

/* ---- Native Recording Pipeline ---- */

#[tauri::command]
async fn rec_start_native(
    window: WebviewWindow,
    app: AppHandle,
    state: State<'_, AppState>,
    config: CaptureConfig,
) -> Result<Value, String> {
    require_role(window.label(), &[WindowRole::Main])?;
    // Prevent concurrent start races across `.await` without holding a Mutex.
    if state
        .rec_starting
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return Err("Recorder is busy".into());
    }
    let _start_guard = StartGuard(&state.rec_starting);

    {
        let active = state.active_capture.lock().unwrap();
        if active.is_some() {
            return Err("Recorder is busy".into());
        }
    }

    let sess = {
        let mut reg = state.registry.lock().unwrap();
        reg.create(window.label(), &state.tmp_dir)
            .map_err(|e| e.to_string())?
    };

    let temp_name = sess
        .temp_target
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("rec.webm")
        .to_string();
    if let Err(e) = state
        .manifests
        .save_now(&Manifest::new(sess.recording_id.clone(), temp_name))
    {
        let mut reg = state.registry.lock().unwrap();
        let _ = reg.transit(&sess.recording_id, RecState::Failed);
        reg.forget(&sess.recording_id);
        return Err(format!("Could not initialize recovery manifest: {e}"));
    }

    let app_for_tick = app.clone();
    let rec_id_for_cap = sess.recording_id.clone();
    let temp_target_for_cap = sess.temp_target.clone();
    let manifest_dir = state.tmp_dir.join("manifests");
    let cap = tokio::task::spawn_blocking(move || {
        capture::start_capture(
            rec_id_for_cap,
            temp_target_for_cap,
            manifest_dir,
            config,
            Box::new(move |secs, paused| {
                let st_str = if paused { "paused" } else { "recording" };
                let payload = json!({ "state": st_str, "seconds": secs });
                emit_to_main(&app_for_tick, "recorder:tick", payload.clone());
                if let Some(fw) = app_for_tick.get_webview_window("floating") {
                    let _ = fw.emit("float:state", payload);
                }
            }),
        )
    })
    .await
    .map_err(|e| e.to_string())?;

    match cap {
        Ok(active_cap) => {
            {
                let mut reg = state.registry.lock().unwrap();
                let _ = reg.transit(&sess.recording_id, RecState::Recording);
            }
            *state.active_capture.lock().unwrap() = Some(active_cap);
            state.rec_active.store(true, Ordering::Relaxed);
            rebuild_tray_menu(&app, true);
            Ok(json!({ "recordingId": sess.recording_id }))
        }
        Err(e) => {
            let mut reg = state.registry.lock().unwrap();
            let _ = reg.transit(&sess.recording_id, RecState::Failed);
            reg.forget(&sess.recording_id);
            state.manifests.remove(&sess.recording_id);
            let _ = fs::remove_file(&sess.temp_target);
            Err(e)
        }
    }
}

#[tauri::command]
async fn rec_pause_native(
    window: WebviewWindow,
    state: State<'_, AppState>,
) -> Result<bool, String> {
    require_role(window.label(), &[WindowRole::Main])?;
    if let Some(cap) = state.active_capture.lock().unwrap().as_ref() {
        cap.paused.store(true, Ordering::Relaxed);
        return Ok(true);
    }
    Ok(false)
}

#[tauri::command]
async fn rec_resume_native(
    window: WebviewWindow,
    state: State<'_, AppState>,
) -> Result<bool, String> {
    require_role(window.label(), &[WindowRole::Main])?;
    if let Some(cap) = state.active_capture.lock().unwrap().as_ref() {
        cap.paused.store(false, Ordering::Relaxed);
        return Ok(true);
    }
    Ok(false)
}

#[tauri::command]
async fn rec_stop_native(
    window: WebviewWindow,
    app: AppHandle,
    state: State<'_, AppState>,
    discard: bool,
) -> Result<Value, String> {
    require_role(window.label(), &[WindowRole::Main])?;
    let mut cap = state
        .active_capture
        .lock()
        .unwrap()
        .take()
        .ok_or_else(|| "No active recording".to_string())?;

    cap.stop_flag.store(true, Ordering::Relaxed);
    let recording_id = cap.recording_id.clone();
    let temp_path = cap.temp_path.clone();
    let cfg = cap.config.clone();

    {
        let mut reg = state.registry.lock().unwrap();
        let _ = reg.transit(&recording_id, RecState::Stopping);
    }

    let join_res = if let Some(jh) = cap.join_handle.take() {
        tokio::task::spawn_blocking(move || jh.join())
            .await
            .map_err(|e| e.to_string())?
            .map_err(|_| "Capture worker panicked".to_string())?
    } else {
        Err("Capture worker missing".into())
    };

    state.rec_active.store(false, Ordering::Relaxed);
    rebuild_tray_menu(&app, false);

    if discard {
        if is_inside_dir(&temp_path, &state.tmp_dir) {
            let _ = fs::remove_file(&temp_path);
        }
        state.manifests.remove(&recording_id);
        let mut reg = state.registry.lock().unwrap();
        let _ = reg.transit(&recording_id, RecState::Discarded);
        reg.forget(&recording_id);
        return Ok(
            json!({ "discarded": true, "durationMs": cap.elapsed_ms.load(Ordering::Relaxed) }),
        );
    }

    let summary = match join_res {
        Ok(s) => s,
        Err(reason) => {
            state.manifests.remove(&recording_id);
            if is_inside_dir(&temp_path, &state.tmp_dir) {
                let _ = fs::remove_file(&temp_path);
            }
            let mut reg = state.registry.lock().unwrap();
            let _ = reg.transit(&recording_id, RecState::Failed);
            reg.forget(&recording_id);
            return Ok(json!({
                "status": "failed",
                "reason": reason,
                "recordingId": recording_id
            }));
        }
    };

    {
        let mut reg = state.registry.lock().unwrap();
        let _ = reg.transit(&recording_id, RecState::Finalizing);
    }

    // Validate WebM container strictly before committing to library
    let st = fs::metadata(&temp_path).ok();
    let mut status = RecState::Completed;
    let mut partial_reason: Option<String> = None;

    if st.as_ref().map(|m| m.len()).unwrap_or(0) == 0 {
        status = RecState::Failed;
        partial_reason = Some("the recording is empty (nothing was written)".into());
    } else {
        match read_head(&temp_path, 4 * 1024 * 1024) {
            Ok(head) => {
                let chk = check_webm(&head);
                if !chk.valid || !chk.has_cluster {
                    status = RecState::Failed;
                    partial_reason =
                        Some("the container is broken (no playable media found)".into());
                } else if summary.write_errors > 0 {
                    status = RecState::Partial;
                    partial_reason = Some(format!(
                        "{} write/encode failure(s) — the video may be truncated",
                        summary.write_errors
                    ));
                }
            }
            Err(_) => {
                status = RecState::Failed;
                partial_reason = Some("could not read the recording file for validation".into());
            }
        }
    }

    if status == RecState::Failed {
        state.manifests.remove(&recording_id);
        if is_inside_dir(&temp_path, &state.tmp_dir) {
            let _ = fs::remove_file(&temp_path);
        }
        let mut reg = state.registry.lock().unwrap();
        let _ = reg.transit(&recording_id, RecState::Failed);
        reg.forget(&recording_id);
        return Ok(json!({
            "status": "failed",
            "reason": partial_reason,
            "recordingId": recording_id
        }));
    }

    let save_dir = state.current_save_dir();
    let _ = fs::create_dir_all(&save_dir);
    let final_base = sanitize_name(&format!("Screen Recording {}", date_stamp()));
    let final_path = unique_path(&save_dir, &final_base, ".webm");
    finalize_move(&temp_path, &final_path).map_err(|e| format!("saving failed ({e})"))?;

    let final_size = fs::metadata(&final_path).map(|m| m.len()).unwrap_or(0);
    let file_name = final_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("recording.webm")
        .to_string();
    let title = final_path
        .file_stem()
        .and_then(|n| n.to_str())
        .unwrap_or("Screen Recording")
        .to_string();

    let gid = {
        let mut lib = state.library.lock().unwrap();
        let id = lib.grant_id(&final_path);
        lib.set_meta(
            &final_path,
            json!({
                "id": id,
                "title": title,
                "fileName": file_name,
                "created": LibraryManager::now_ms(),
                "durationMs": summary.duration_ms,
                "size": final_size,
                "thumb": summary.thumb,
                "type": cfg.source_type,
                "sourceName": cfg.source_name,
                "fps": cfg.fps,
                "quality": cfg.quality,
                "resolution": cfg.resolution,
                "mic": summary.mic,
                "systemAudio": summary.system_audio,
                "webcam": false,
                "partial": status == RecState::Partial,
                "partialReason": partial_reason,
                "recovered": false
            }),
        );
        id
    };

    state.manifests.remove(&recording_id);
    {
        let mut reg = state.registry.lock().unwrap();
        let _ = reg.transit(&recording_id, status);
        reg.forget(&recording_id);
    }

    emit_to_main(
        &app,
        "recordings:changed",
        json!({ "t": LibraryManager::now_ms() }),
    );

    Ok(json!({
        "status": if status == RecState::Partial { "partial" } else { "completed" },
        "reason": partial_reason,
        "recordingId": recording_id,
        "id": gid,
        "fileName": file_name,
        "size": final_size,
        "durationMs": summary.duration_ms
    }))
}

#[tauri::command]
async fn rec_state(
    window: WebviewWindow,
    app: AppHandle,
    state: State<'_, AppState>,
    payload: Value,
) -> Result<(), String> {
    require_role(window.label(), &[WindowRole::Main])?;
    let active = matches!(
        payload.get("state").and_then(|v| v.as_str()),
        Some("recording" | "paused" | "stopping")
    );
    state.rec_active.store(active, Ordering::Relaxed);
    rebuild_tray_menu(&app, active);
    if let Some(fw) = app.get_webview_window("floating") {
        let _ = fw.emit("float:state", payload);
    }
    Ok(())
}

/* ---- Library Commands ---- */

#[tauri::command]
fn recordings_list(
    window: WebviewWindow,
    state: State<'_, AppState>,
) -> Result<Vec<LibraryItem>, String> {
    require_role(window.label(), &[WindowRole::Main])?;
    let save_dir = state.current_save_dir();
    let mut lib = state.library.lock().unwrap();
    Ok(lib.list_recordings(&save_dir))
}

#[tauri::command]
fn recording_delete(
    window: WebviewWindow,
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
) -> Result<bool, String> {
    require_role(window.label(), &[WindowRole::Main])?;
    let save_dir = state.current_save_dir();
    let mut lib = state.library.lock().unwrap();
    let path = resolve_owned_recording(&lib, &save_dir, &id)?;
    let _ = fs::remove_file(&path);
    lib.remove_meta(&path);
    lib.revoke_path(&path);
    drop(lib);
    emit_to_main(
        &app,
        "recordings:changed",
        json!({ "t": LibraryManager::now_ms() }),
    );
    Ok(true)
}

#[tauri::command]
fn recording_rename(
    window: WebviewWindow,
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    new_name: String,
) -> Result<String, String> {
    require_role(window.label(), &[WindowRole::Main])?;
    let save_dir = state.current_save_dir();
    let mut lib = state.library.lock().unwrap();
    let old_path = resolve_owned_recording(&lib, &save_dir, &id)?;
    let base = sanitize_name(&new_name);
    let target = unique_path(&save_dir, &base, ".webm");
    if target != old_path {
        fs::rename(&old_path, &target).map_err(|e| e.to_string())?;
    }
    let st = fs::metadata(&target).map_err(|e| e.to_string())?;
    let mut meta = lib.get_meta(&old_path).unwrap_or_else(|| json!({}));
    let keep_id = lib
        .revoke_path(&old_path)
        .unwrap_or_else(|| lib.grant_id(&target));
    lib.remove_meta(&old_path);
    lib.id_to_path.insert(keep_id.clone(), target.clone());
    lib.path_to_id.insert(target.clone(), keep_id.clone());

    if let Some(obj) = meta.as_object_mut() {
        obj.insert("id".into(), Value::String(keep_id.clone()));
        obj.insert(
            "title".into(),
            Value::String(
                target
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or(&base)
                    .to_string(),
            ),
        );
        obj.insert(
            "fileName".into(),
            Value::String(
                target
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("recording.webm")
                    .to_string(),
            ),
        );
        obj.insert("size".into(), json!(st.len()));
    }
    lib.set_meta(&target, meta);
    drop(lib);
    emit_to_main(
        &app,
        "recordings:changed",
        json!({ "t": LibraryManager::now_ms() }),
    );
    Ok(keep_id)
}

#[tauri::command]
fn recording_open(
    window: WebviewWindow,
    state: State<'_, AppState>,
    id: String,
) -> Result<bool, String> {
    require_role(window.label(), &[WindowRole::Main])?;
    let save_dir = state.current_save_dir();
    let lib = state.library.lock().unwrap();
    let path = resolve_owned_recording(&lib, &save_dir, &id)?;
    platform::reveal_in_folder(&path)?;
    Ok(true)
}

#[tauri::command]
fn recording_path(
    window: WebviewWindow,
    state: State<'_, AppState>,
    id: String,
) -> Result<String, String> {
    require_role(window.label(), &[WindowRole::Main])?;
    let save_dir = state.current_save_dir();
    let lib = state.library.lock().unwrap();
    let path = resolve_owned_recording(&lib, &save_dir, &id)?;
    Ok(path.to_string_lossy().to_string())
}

#[tauri::command]
async fn recordings_folder_pick(
    window: WebviewWindow,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<Value, String> {
    require_role(window.label(), &[WindowRole::Main])?;
    let current = state.current_save_dir();
    let picked = tokio::task::spawn_blocking(move || {
        app.dialog()
            .file()
            .set_title("Choose recordings folder")
            .set_directory(current)
            .blocking_pick_folder()
    })
    .await
    .map_err(|e| e.to_string())?;

    let Some(fp) = picked else {
        return Ok(Value::Null);
    };
    let dir = fp.into_path().map_err(|e| e.to_string())?;
    if provision_save_dir(&dir).is_err() {
        return Ok(
            json!({ "error": "That folder is not writable — the recordings folder was not changed." }),
        );
    }
    let dir_str = dir.to_string_lossy().to_string();
    *state.save_dir.lock().unwrap() = dir;
    {
        let mut s = state.settings.lock().unwrap();
        s.save_dir = Some(dir_str.clone());
        let mut store = state.settings_store.lock().unwrap();
        store.data = serde_json::to_value(&*s).unwrap();
        store.save();
    }
    Ok(Value::String(dir_str))
}

#[tauri::command]
fn recordings_folder_open(
    window: WebviewWindow,
    state: State<'_, AppState>,
) -> Result<bool, String> {
    require_role(window.label(), &[WindowRole::Main])?;
    let dir = state.current_save_dir();
    platform::open_folder(&dir)?;
    Ok(true)
}

/* ---- Crash Recovery Commands ---- */

#[tauri::command]
fn recovery_list(
    window: WebviewWindow,
    state: State<'_, AppState>,
) -> Result<Vec<RecoveryEntry>, String> {
    require_role(window.label(), &[WindowRole::Main])?;
    let lib = state.library.lock().unwrap();
    Ok(lib.scan_recoverables(&state.tmp_dir, &state.manifests))
}

#[tauri::command]
fn recovery_recover(
    window: WebviewWindow,
    app: AppHandle,
    state: State<'_, AppState>,
    session_id: String,
) -> Result<Value, String> {
    require_role(window.label(), &[WindowRole::Main])?;
    if !is_valid_session_id(&session_id) {
        return Err("bad recovery id".into());
    }
    let m = state
        .manifests
        .load(&session_id)
        .ok_or("No such recovery entry")?;
    let temp_path = state.tmp_dir.join(&m.temp_file_name);
    if !is_inside_dir(&temp_path, &state.tmp_dir) || !temp_path.exists() {
        return Err("The recoverable file is gone".into());
    }
    let head = read_head(&temp_path, 4 * 1024 * 1024).map_err(|e| e.to_string())?;
    let chk = check_webm(&head);
    if !chk.has_cluster {
        return Err("This footage is broken (container has no media) — use Delete.".into());
    }
    let save_dir = state.current_save_dir();
    let final_path = unique_path(
        &save_dir,
        &sanitize_name(&format!("Recovered Recording {}", date_stamp())),
        ".webm",
    );
    finalize_move(&temp_path, &final_path).map_err(|e| e.to_string())?;
    let size = fs::metadata(&final_path).map(|s| s.len()).unwrap_or(0);
    let file_name = final_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("Recovered.webm")
        .to_string();
    let title = final_path
        .file_stem()
        .and_then(|n| n.to_str())
        .unwrap_or("Recovered Recording")
        .to_string();

    let gid = {
        let mut lib = state.library.lock().unwrap();
        let id = lib.grant_id(&final_path);
        lib.set_meta(
            &final_path,
            json!({
                "id": id,
                "title": title,
                "fileName": file_name,
                "created": LibraryManager::now_ms(),
                "durationMs": 0,
                "size": size,
                "recovered": true,
                "partial": m.write_failures > 0,
                "type": "screen"
            }),
        );
        lib.dismissed_recovery.remove(&session_id);
        id
    };
    state.manifests.remove(&session_id);
    emit_to_main(
        &app,
        "recordings:changed",
        json!({ "t": LibraryManager::now_ms() }),
    );
    Ok(json!({ "ok": true, "id": gid, "fileName": file_name, "size": size }))
}

#[tauri::command]
fn recovery_delete(
    window: WebviewWindow,
    state: State<'_, AppState>,
    session_id: String,
) -> Result<bool, String> {
    require_role(window.label(), &[WindowRole::Main])?;
    if !is_valid_session_id(&session_id) {
        return Err("bad recovery id".into());
    }
    if let Some(m) = state.manifests.load(&session_id) {
        let temp_path = state.tmp_dir.join(&m.temp_file_name);
        if is_inside_dir(&temp_path, &state.tmp_dir) {
            let _ = fs::remove_file(&temp_path);
        }
    }
    state.manifests.remove(&session_id);
    state
        .library
        .lock()
        .unwrap()
        .dismissed_recovery
        .remove(&session_id);
    Ok(true)
}

#[tauri::command]
fn recovery_dismiss(
    window: WebviewWindow,
    state: State<'_, AppState>,
    session_id: String,
) -> Result<bool, String> {
    require_role(window.label(), &[WindowRole::Main])?;
    if !is_valid_session_id(&session_id) {
        return Err("bad recovery id".into());
    }
    state
        .library
        .lock()
        .unwrap()
        .dismissed_recovery
        .insert(session_id);
    Ok(true)
}

/* ---- Floating Control Bar & Region Overlay ---- */

#[derive(Debug, Deserialize)]
struct BoundsPayload {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

fn compute_float_logical_pos(
    work_x: i32,
    work_y: i32,
    work_w: u32,
    work_h: u32,
    scale_factor: f64,
    win_w: f64,
    win_h: f64,
) -> (f64, f64) {
    let sf = if scale_factor > 0.0 {
        scale_factor
    } else {
        1.0
    };
    let lx = work_x as f64 / sf;
    let ly = work_y as f64 / sf;
    let lw = (work_w as f64 / sf).max(win_w);
    let lh = (work_h as f64 / sf).max(win_h);

    let px = (lx + (lw - win_w) / 2.0).clamp(lx, lx + lw - win_w);
    let py = (ly + lh - win_h - 24.0).clamp(ly, ly + lh - win_h);
    (px, py)
}

#[tauri::command]
async fn float_show(
    window: WebviewWindow,
    app: AppHandle,
    bounds: Option<BoundsPayload>,
) -> Result<bool, String> {
    require_role(window.label(), &[WindowRole::Main])?;
    const FLOAT_W: f64 = 300.0;
    const FLOAT_H: f64 = 64.0;

    // Pick matching monitor (from logical bounds center) or fall back to main/primary monitor.
    let monitors = window.available_monitors().unwrap_or_default();
    let target_mon = bounds
        .as_ref()
        .and_then(|b| {
            let cx = b.x + b.width / 2.0;
            let cy = b.y + b.height / 2.0;
            monitors.iter().find(|m| {
                let sf = m.scale_factor();
                let mx = m.position().x as f64 / sf;
                let my = m.position().y as f64 / sf;
                let mw = m.size().width as f64 / sf;
                let mh = m.size().height as f64 / sf;
                cx >= mx && cx <= mx + mw && cy >= my && cy <= my + mh
            })
        })
        .cloned()
        .or_else(|| window.current_monitor().ok().flatten())
        .or_else(|| app.primary_monitor().ok().flatten());

    let (px, py) = if let Some(mon) = target_mon {
        let wa = mon.work_area();
        compute_float_logical_pos(
            wa.position.x,
            wa.position.y,
            wa.size.width,
            wa.size.height,
            mon.scale_factor(),
            FLOAT_W,
            FLOAT_H,
        )
    } else if let Some(b) = bounds {
        (
            b.x + (b.width - FLOAT_W) / 2.0,
            (b.y + b.height - FLOAT_H - 46.0).max(b.y),
        )
    } else {
        (200.0, 200.0)
    };

    if let Some(existing) = app.get_webview_window("floating") {
        let _ = existing.set_position(LogicalPosition::new(px, py));
        let _ = existing.set_always_on_top(true);
        let _ = existing.show();
        let _ = existing.emit("float:state", json!({ "state": "recording", "seconds": 0 }));
        return Ok(true);
    }

    let float_win = WebviewWindowBuilder::new(
        &app,
        "floating",
        WebviewUrl::App("floating/index.html".into()),
    )
    .title("Rekzora Controls")
    .position(px, py)
    .inner_size(FLOAT_W, FLOAT_H)
    .decorations(false)
    .transparent(true)
    .resizable(false)
    .shadow(false)
    .skip_taskbar(true)
    .always_on_top(true)
    .focused(false)
    .visible(true)
    .build()
    .map_err(|e| e.to_string())?;

    let _ = float_win.set_position(LogicalPosition::new(px, py));
    let _ = float_win.set_always_on_top(true);
    let _ = float_win.show();
    let _ = float_win.emit("float:state", json!({ "state": "recording", "seconds": 0 }));
    Ok(true)
}

#[tauri::command]
async fn float_hide(window: WebviewWindow, app: AppHandle) -> Result<bool, String> {
    require_role(window.label(), &[WindowRole::Main])?;
    if let Some(fw) = app.get_webview_window("floating") {
        let _ = fw.hide();
    }
    Ok(true)
}

#[tauri::command]
fn float_action(window: WebviewWindow, app: AppHandle, action: String) -> Result<(), String> {
    require_role(window.label(), &[WindowRole::Floating])?;
    if action.len() < 2
        || action.len() > 24
        || !action.bytes().all(|b| b.is_ascii_lowercase() || b == b'-')
    {
        return Ok(());
    }
    emit_to_main(
        &app,
        "recorder:action",
        json!({ "source": "float", "action": action }),
    );
    Ok(())
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RegionBeginPayload {
    source_id: Option<String>,
    bounds: BoundsPayload,
    scale_factor: Option<f64>,
}

#[tauri::command]
async fn region_begin(
    window: WebviewWindow,
    app: AppHandle,
    state: State<'_, AppState>,
    payload: RegionBeginPayload,
) -> Result<bool, String> {
    require_role(window.label(), &[WindowRole::Main])?;
    let b = &payload.bounds;
    if !(b.x.is_finite()
        && b.y.is_finite()
        && b.width.is_finite()
        && b.height.is_finite()
        && b.width >= 8.0
        && b.height >= 8.0
        && b.width <= 16384.0
        && b.height <= 16384.0)
    {
        return Err("region bounds out of range".into());
    }
    *state.region_ctx.lock().unwrap() = Some(json!({
        "sourceId": payload.source_id,
        "bounds": { "x": b.x, "y": b.y, "width": b.width, "height": b.height },
        "scaleFactor": payload.scale_factor.unwrap_or(1.0)
    }));

    if let Some(existing) = app.get_webview_window("region") {
        let _ = existing.set_position(LogicalPosition::new(b.x, b.y));
        let _ = existing.set_size(LogicalSize::new(b.width, b.height));
        let _ = existing.show();
        let _ = existing.set_focus();
        return Ok(true);
    }

    let rw = WebviewWindowBuilder::new(&app, "region", WebviewUrl::App("region/index.html".into()))
        .title("Select Region")
        .position(b.x, b.y)
        .inner_size(b.width, b.height)
        .decorations(false)
        .transparent(true)
        .resizable(false)
        .shadow(false)
        .skip_taskbar(true)
        .always_on_top(true)
        .visible(true)
        .build()
        .map_err(|e| e.to_string())?;
    let _ = rw.set_position(LogicalPosition::new(b.x, b.y));
    let _ = rw.set_size(LogicalSize::new(b.width, b.height));
    let _ = rw.set_focus();
    Ok(true)
}

#[tauri::command]
fn region_get_bounds(window: WebviewWindow, state: State<'_, AppState>) -> Result<Value, String> {
    require_role(window.label(), &[WindowRole::Main])?;
    Ok(state
        .region_ctx
        .lock()
        .unwrap()
        .clone()
        .unwrap_or(Value::Null))
}

#[tauri::command]
fn region_done(window: WebviewWindow, app: AppHandle, rect: Value) -> Result<(), String> {
    require_role(window.label(), &[WindowRole::Region])?;
    let clean = sanitize_region_rect(&rect).unwrap_or(Value::Null);
    if let Some(rw) = app.get_webview_window("region") {
        let _ = rw.close();
    }
    emit_to_main(&app, "region:result", json!({ "rect": clean }));
    Ok(())
}

#[tauri::command]
fn region_cancel(window: WebviewWindow, app: AppHandle) -> Result<(), String> {
    require_role(window.label(), &[WindowRole::Region])?;
    if let Some(rw) = app.get_webview_window("region") {
        let _ = rw.close();
    }
    emit_to_main(&app, "region:result", json!({ "rect": Value::Null }));
    Ok(())
}

/* ---- Window, App, Clipboard, Drag, Share ---- */

#[tauri::command]
async fn app_window(
    window: WebviewWindow,
    state: State<'_, AppState>,
    cmd: String,
) -> Result<(), String> {
    require_role(window.label(), &[WindowRole::Main])?;
    match cmd.as_str() {
        "minimize" => {
            let _ = window.minimize();
        }
        "maximize" => {
            if window.is_maximized().unwrap_or(false) {
                let _ = window.unmaximize();
            } else {
                let _ = window.maximize();
            }
        }
        "close" => {
            let close_to_tray = state.settings.lock().unwrap().close_to_tray;
            if close_to_tray || state.rec_active.load(Ordering::Relaxed) {
                let _ = window.hide();
            } else {
                let _ = window.close();
            }
        }
        "show" => {
            let _ = window.unminimize();
            let _ = window.show();
            let _ = window.set_focus();
        }
        _ => {}
    }
    Ok(())
}

#[tauri::command]
fn app_quit(
    window: WebviewWindow,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<(), String> {
    require_role(window.label(), &[WindowRole::Main])?;
    if state.rec_active.load(Ordering::Relaxed) {
        emit_to_main(&app, "recorder:action", json!({ "action": "stop" }));
        show_main_window(&app);
        return Err("Stop the active recording before quitting".into());
    }
    state.quitting.store(true, Ordering::Relaxed);
    app.exit(0);
    Ok(())
}

#[tauri::command]
fn app_version(window: WebviewWindow) -> Result<Value, String> {
    require_role(
        window.label(),
        &[WindowRole::Main, WindowRole::Floating, WindowRole::Region],
    )?;
    Ok(json!({
        "version": APP_VERSION,
        "platform": std::env::consts::OS
    }))
}

#[tauri::command]
fn app_clipboard_write(
    window: WebviewWindow,
    app: AppHandle,
    text: String,
) -> Result<bool, String> {
    require_role(window.label(), &[WindowRole::Main])?;
    let clamped: String = text.chars().take(8192).collect();
    app.clipboard()
        .write_text(clamped)
        .map_err(|e| e.to_string())?;
    Ok(true)
}

#[tauri::command]
fn app_open_external(window: WebviewWindow, app: AppHandle, url: String) -> Result<(), String> {
    require_role(window.label(), &[WindowRole::Main])?;
    if is_safe_https_url(&url) {
        let _ = app.opener().open_url(url, None::<&str>);
    }
    Ok(())
}

#[tauri::command]
fn app_log(window: WebviewWindow, args: Vec<String>) -> Result<(), String> {
    require_role(
        window.label(),
        &[WindowRole::Main, WindowRole::Floating, WindowRole::Region],
    )?;
    let joined = args
        .into_iter()
        .take(10)
        .map(|s| s.replace(['\r', '\n'], " "))
        .collect::<Vec<_>>()
        .join(" ");
    println!("[renderer:{}] {}", window.label(), joined);
    Ok(())
}

#[tauri::command]
async fn app_drag_start(
    window: WebviewWindow,
    app: AppHandle,
    state: State<'_, AppState>,
    recording_id: String,
) -> Result<bool, String> {
    require_role(window.label(), &[WindowRole::Main])?;
    let save_dir = state.current_save_dir();
    let file_path = {
        let lib = state.library.lock().unwrap();
        resolve_owned_recording(&lib, &save_dir, &recording_id)?
    };

    let (tx, rx) = std::sync::mpsc::channel();
    let win_clone = window.clone();
    app.run_on_main_thread(move || {
        let icon_bytes = include_bytes!("../../assets/icon-32.png").to_vec();
        #[cfg(target_os = "linux")]
        let res = match win_clone.gtk_window() {
            Ok(gtk_win) => drag::start_drag(
                &gtk_win,
                drag::DragItem::Files(vec![file_path]),
                drag::Image::Raw(icon_bytes),
                |_result, _pos| {},
                drag::Options::default(),
            )
            .map_err(|e| e.to_string()),
            Err(e) => Err(e.to_string()),
        };
        #[cfg(not(target_os = "linux"))]
        let res = drag::start_drag(
            &win_clone,
            drag::DragItem::Files(vec![file_path]),
            drag::Image::Raw(icon_bytes),
            |_result, _pos| {},
            drag::Options::default(),
        )
        .map_err(|e| e.to_string());
        let _ = tx.send(res);
    })
    .map_err(|e| e.to_string())?;

    rx.recv().map_err(|_| "Drag aborted".to_string())??;
    Ok(true)
}

#[tauri::command]
async fn share_apps(
    window: WebviewWindow,
    state: State<'_, AppState>,
    force: Option<bool>,
) -> Result<Vec<PublicShareApp>, String> {
    require_role(window.label(), &[WindowRole::Main])?;
    let force_scan = force.unwrap_or(false);
    {
        let cache = state.share_cache.lock().unwrap();
        if !force_scan {
            if let Some(t) = cache.0 {
                if t.elapsed() < Duration::from_secs(300) {
                    return Ok(cache.1.iter().map(|a| a.to_public()).collect());
                }
            }
        }
    }
    let found = tokio::task::spawn_blocking(detect_share_apps)
        .await
        .map_err(|e| e.to_string())?;
    let public: Vec<PublicShareApp> = found.iter().map(|a| a.to_public()).collect();
    *state.share_cache.lock().unwrap() = (Some(Instant::now()), found);
    Ok(public)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ShareLaunchPayload {
    app_id: String,
    recording_id: String,
}

#[tauri::command]
fn share_launch(
    window: WebviewWindow,
    state: State<'_, AppState>,
    payload: ShareLaunchPayload,
) -> Result<Value, String> {
    require_role(window.label(), &[WindowRole::Main])?;
    let save_dir = state.current_save_dir();
    let file_path = {
        let lib = state.library.lock().unwrap();
        resolve_owned_recording(&lib, &save_dir, &payload.recording_id)
            .map_err(|_| "recording is not in the library".to_string())?
    };
    let app = {
        let cache = state.share_cache.lock().unwrap();
        cache
            .1
            .iter()
            .find(|a| a.id == payload.app_id)
            .cloned()
            .ok_or_else(|| format!("{} is not installed", payload.app_id))?
    };
    launch_share_app(&app, &file_path)?;
    Ok(json!({ "ok": true, "appId": payload.app_id }))
}

#[tauri::command]
fn share_openwith(
    window: WebviewWindow,
    state: State<'_, AppState>,
    recording_id: String,
) -> Result<bool, String> {
    require_role(window.label(), &[WindowRole::Main])?;
    let save_dir = state.current_save_dir();
    let lib = state.library.lock().unwrap();
    let file_path = resolve_owned_recording(&lib, &save_dir, &recording_id)?;
    platform::open_with_dialog(&file_path)?;
    Ok(true)
}

/* ---- Custom Byte-Range Video Protocol: rekzora-video://<id>/video ---- */

fn build_video_http_response(
    file: &mut File,
    file_size: u64,
    method: &Method,
    range_header: Option<&str>,
) -> Response<Vec<u8>> {
    const MAX_RANGE_CHUNK: u64 = 4 * 1024 * 1024;
    const MAX_FULL_GET_BYTES: u64 = 256 * 1024 * 1024;

    if *method == Method::OPTIONS {
        return Response::builder()
            .status(StatusCode::NO_CONTENT)
            .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
            .header(header::ACCESS_CONTROL_ALLOW_METHODS, "GET, HEAD, OPTIONS")
            .header(header::ACCESS_CONTROL_ALLOW_HEADERS, "Range")
            .body(Vec::new())
            .unwrap();
    }

    if let Some(range_val) = range_header {
        if let Some(spec) = range_val.strip_prefix("bytes=") {
            let bad_range = || {
                Response::builder()
                    .status(StatusCode::RANGE_NOT_SATISFIABLE)
                    .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
                    .header(header::CONTENT_RANGE, format!("bytes */{file_size}"))
                    .body(Vec::new())
                    .unwrap()
            };
            let spec = spec.trim();
            let mut parts = spec.splitn(2, '-');
            let s_str = parts.next().unwrap_or("").trim();
            let Some(e_str) = parts.next().map(str::trim) else {
                return bad_range();
            };
            if s_str.is_empty() && e_str.is_empty() {
                return bad_range();
            }
            let start = if s_str.is_empty() {
                let Ok(suffix) = e_str.parse::<u64>() else {
                    return bad_range();
                };
                if suffix == 0 {
                    return bad_range();
                }
                file_size.saturating_sub(suffix)
            } else {
                let Ok(s) = s_str.parse::<u64>() else {
                    return bad_range();
                };
                s
            };
            let req_end = if s_str.is_empty() || e_str.is_empty() {
                (start.saturating_add(MAX_RANGE_CHUNK - 1)).min(file_size.saturating_sub(1))
            } else {
                let Ok(e) = e_str.parse::<u64>() else {
                    return bad_range();
                };
                e.min(file_size.saturating_sub(1))
                    .min(start.saturating_add(MAX_RANGE_CHUNK - 1))
            };

            if file_size == 0 || start > req_end || start >= file_size {
                return bad_range();
            }
            let len = (req_end - start + 1) as usize;
            let body = if *method == Method::HEAD {
                Vec::new()
            } else {
                let mut buf = vec![0u8; len];
                if file.seek(SeekFrom::Start(start)).is_err() || file.read_exact(&mut buf).is_err()
                {
                    return Response::builder()
                        .status(StatusCode::INTERNAL_SERVER_ERROR)
                        .body(Vec::new())
                        .unwrap();
                }
                buf
            };
            return Response::builder()
                .status(StatusCode::PARTIAL_CONTENT)
                .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
                .header(header::CONTENT_TYPE, "video/webm")
                .header(header::ACCEPT_RANGES, "bytes")
                .header(header::CACHE_CONTROL, "no-store")
                .header(
                    header::CONTENT_RANGE,
                    format!("bytes {start}-{req_end}/{file_size}"),
                )
                .header(header::CONTENT_LENGTH, len.to_string())
                .body(body)
                .unwrap();
        }
    }

    // Non-Range request MUST return 200 OK with the full file (never 206 without Content-Range),
    // guarded against unbounded RAM allocation on very large recordings.
    if *method != Method::HEAD && file_size > MAX_FULL_GET_BYTES {
        return Response::builder()
            .status(StatusCode::RANGE_NOT_SATISFIABLE)
            .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
            .header(header::ACCEPT_RANGES, "bytes")
            .header(header::CONTENT_RANGE, format!("bytes */{file_size}"))
            .body(Vec::new())
            .unwrap();
    }
    let body = if *method == Method::HEAD {
        Vec::new()
    } else {
        let mut buf = Vec::with_capacity(file_size as usize);
        if file.seek(SeekFrom::Start(0)).is_err() || file.read_to_end(&mut buf).is_err() {
            return Response::builder()
                .status(StatusCode::INTERNAL_SERVER_ERROR)
                .body(Vec::new())
                .unwrap();
        }
        buf
    };
    Response::builder()
        .status(StatusCode::OK)
        .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
        .header(header::CONTENT_TYPE, "video/webm")
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::CACHE_CONTROL, "no-store")
        .header(header::CONTENT_LENGTH, file_size.to_string())
        .body(body)
        .unwrap()
}

fn extract_video_id_from_uri(uri: &str) -> &str {
    // Handles:
    // - `rekzora-video://localhost/<id>/video` (Windows WebView2 via wry revert_uri_work_around)
    // - `rekzora-video://<id>/video` (macOS / Linux)
    // - `http(s)://rekzora-video.localhost/<id>/video` (un-reverted fallback)
    let tail = if let Some(rest) = uri.strip_prefix("rekzora-video://") {
        rest
    } else if let Some(idx) = uri.find("rekzora-video.localhost/") {
        &uri[idx + "rekzora-video.localhost/".len()..]
    } else {
        ""
    };
    for seg in tail.split('/') {
        let clean = seg.split('?').next().unwrap_or(seg);
        if clean.is_empty() || clean.eq_ignore_ascii_case("localhost") {
            continue;
        }
        return clean;
    }
    ""
}

fn handle_video_protocol(
    app: &AppHandle,
    request: tauri::http::Request<Vec<u8>>,
) -> Response<Vec<u8>> {
    let not_found = || {
        Response::builder()
            .status(StatusCode::NOT_FOUND)
            .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
            .body(b"not found".to_vec())
            .unwrap()
    };

    if request.method() == Method::OPTIONS {
        return Response::builder()
            .status(StatusCode::NO_CONTENT)
            .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
            .header(header::ACCESS_CONTROL_ALLOW_METHODS, "GET, HEAD, OPTIONS")
            .header(header::ACCESS_CONTROL_ALLOW_HEADERS, "Range")
            .body(Vec::new())
            .unwrap();
    }

    let uri = request.uri().to_string();
    let rec_id = extract_video_id_from_uri(&uri);

    let state = app.state::<AppState>();
    let save_dir = state.current_save_dir();
    let file_path = {
        let lib = state.library.lock().unwrap();
        resolve_owned_recording(&lib, &save_dir, rec_id).ok()
    };
    let Some(file_path) = file_path else {
        return not_found();
    };

    let Ok(mut f) = File::open(&file_path) else {
        return not_found();
    };
    let Ok(meta) = f.metadata() else {
        return not_found();
    };
    if !meta.is_file() {
        return not_found();
    }
    let file_size = meta.len();
    let range_hdr = request
        .headers()
        .get(header::RANGE)
        .and_then(|v| v.to_str().ok());
    build_video_http_response(&mut f, file_size, request.method(), range_hdr)
}

/* ==================== Application Entry ==================== */

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    platform::set_app_user_model_id();
    let app_state = AppState::new();

    tauri::Builder::default()
        .manage(app_state)
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            show_main_window(app);
        }))
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_drag::init())
        .register_uri_scheme_protocol("rekzora-video", |ctx, req| {
            handle_video_protocol(ctx.app_handle(), req)
        })
        .invoke_handler(tauri::generate_handler![
            settings_get,
            settings_set,
            sources_get,
            capture_select_source,
            screen_primary_fast,
            rec_start_native,
            rec_pause_native,
            rec_resume_native,
            rec_stop_native,
            rec_state,
            recordings_list,
            recording_delete,
            recording_rename,
            recording_open,
            recording_path,
            recordings_folder_pick,
            recordings_folder_open,
            recovery_list,
            recovery_recover,
            recovery_delete,
            recovery_dismiss,
            float_show,
            float_hide,
            float_action,
            region_begin,
            region_get_bounds,
            region_done,
            region_cancel,
            app_window,
            app_quit,
            app_version,
            app_clipboard_write,
            app_open_external,
            app_log,
            app_drag_start,
            share_apps,
            share_launch,
            share_openwith
        ])
        .setup(|app| {
            let handle = app.handle().clone();
            let state = app.state::<AppState>();

            // System tray
            let tray_builder = TrayIconBuilder::with_id("main-tray")
                .tooltip("Rekzora — Ready")
                .on_tray_icon_event(|tray, event| {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } = event
                    {
                        show_main_window(tray.app_handle());
                    }
                })
                .on_menu_event(|app_h, ev| match ev.id.as_ref() {
                    "tray_open" => show_main_window(app_h),
                    "tray_folder" => {
                        let dir = app_h.state::<AppState>().current_save_dir();
                        let _ = platform::open_folder(&dir);
                    }
                    "tray_quit" => {
                        let st = app_h.state::<AppState>();
                        if st.rec_active.load(Ordering::Relaxed) {
                            let app_cb = app_h.clone();
                            app_h
                                .dialog()
                                .message("A recording is still in progress. Stop & save before quitting?")
                                .title("Recording in progress")
                                .kind(MessageDialogKind::Warning)
                                .buttons(MessageDialogButtons::YesNo)
                                .show(move |answer| {
                                    if answer {
                                        emit_to_main(&app_cb, "recorder:action", json!({ "action": "stop" }));
                                        show_main_window(&app_cb);
                                    }
                                });
                            return;
                        }
                        st.quitting.store(true, Ordering::Relaxed);
                        app_h.exit(0);
                    }
                    _ => {}
                });

            let tray_builder = if let Some(icon) = app.default_window_icon() {
                tray_builder.icon(icon.clone())
            } else {
                tray_builder
            };
            let _ = tray_builder.build(app);
            rebuild_tray_menu(&handle, false);

            // Global shortcuts
            register_hotkeys(&handle, &state);

            // Show main window once ready
            if let Some(main_win) = app.get_webview_window("main") {
                let _ = main_win.show();
            }

            // Warm share app cache in background
            let handle_bg = handle.clone();
            tauri::async_runtime::spawn(async move {
                let found = tokio::task::spawn_blocking(detect_share_apps)
                    .await
                    .unwrap_or_default();
                let st = handle_bg.state::<AppState>();
                *st.share_cache.lock().unwrap() = (Some(Instant::now()), found);
            });

            Ok(())
        })
        .on_window_event(|window, event| {
            if window.label() == "main" {
                if let WindowEvent::CloseRequested { api, .. } = event {
                    let st = window.app_handle().state::<AppState>();
                    let close_to_tray = st.settings.lock().unwrap().close_to_tray;
                    if !st.quitting.load(Ordering::Relaxed)
                        && (close_to_tray || st.rec_active.load(Ordering::Relaxed))
                    {
                        api.prevent_close();
                        let _ = window.hide();
                    }
                }
            }
        })
        .run(tauri::generate_context!())
        .expect("error while running Rekzora");
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use tempfile::NamedTempFile;

    #[test]
    fn video_protocol_never_returns_206_without_content_range() {
        let mut tmp = NamedTempFile::new().unwrap();
        let data = vec![0x42u8; 5 * 1024 * 1024]; // 5 MB > 4 MB chunk limit
        tmp.write_all(&data).unwrap();
        let mut f = File::open(tmp.path()).unwrap();
        let size = data.len() as u64;

        // Non-Range GET -> must return 200 OK with full file
        let resp = build_video_http_response(&mut f, size, &Method::GET, None);
        assert_eq!(resp.status(), StatusCode::OK);
        assert_eq!(resp.body().len(), data.len());
        assert_eq!(
            resp.headers().get(header::CONTENT_LENGTH).unwrap(),
            &size.to_string()
        );

        // Range GET -> must return 206 Partial Content WITH Content-Range
        let range_resp =
            build_video_http_response(&mut f, size, &Method::GET, Some("bytes=0-1023"));
        assert_eq!(range_resp.status(), StatusCode::PARTIAL_CONTENT);
        assert_eq!(range_resp.body().len(), 1024);
        assert_eq!(
            range_resp.headers().get(header::CONTENT_RANGE).unwrap(),
            &format!("bytes 0-1023/{size}")
        );

        // HEAD -> empty body with full Content-Length
        let head_resp = build_video_http_response(&mut f, size, &Method::HEAD, None);
        assert_eq!(head_resp.status(), StatusCode::OK);
        assert!(head_resp.body().is_empty());
    }

    #[test]
    fn video_uri_parser_handles_windows_localhost_and_unix_forms() {
        assert_eq!(
            extract_video_id_from_uri("rekzora-video://localhost/r_7kg6qz8xlu6e/video"),
            "r_7kg6qz8xlu6e"
        );
        assert_eq!(
            extract_video_id_from_uri("rekzora-video://r_7kg6qz8xlu6e/video"),
            "r_7kg6qz8xlu6e"
        );
        assert_eq!(
            extract_video_id_from_uri("http://rekzora-video.localhost/r_7kg6qz8xlu6e/video"),
            "r_7kg6qz8xlu6e"
        );
        assert_eq!(
            extract_video_id_from_uri("https://rekzora-video.localhost/r_7kg6qz8xlu6e/video?t=1"),
            "r_7kg6qz8xlu6e"
        );
        assert_eq!(extract_video_id_from_uri("rekzora-video://localhost/"), "");
    }

    #[test]
    fn float_position_clamps_inside_high_dpi_work_area() {
        // 1920x1080 physical @ 1.5x DPI -> 1280x680 logical work area (taskbar 40px logical)
        let (px, py) = compute_float_logical_pos(0, 0, 1920, 1020, 1.5, 300.0, 64.0);
        assert_eq!(px, 490.0);
        assert_eq!(py, 592.0);
        assert!(py + 64.0 <= 680.0);

        // Negative secondary monitor offset
        let (px2, py2) = compute_float_logical_pos(-1920, 0, 1920, 1040, 1.0, 300.0, 64.0);
        assert_eq!(px2, -1110.0);
        assert_eq!(py2, 952.0);
    }

    #[test]
    fn video_protocol_rejects_malformed_ranges() {
        let mut tmp = NamedTempFile::new().unwrap();
        tmp.write_all(&[0x55u8; 4096]).unwrap();
        let mut f = File::open(tmp.path()).unwrap();
        for bad in [
            "bytes=abc-100",
            "bytes=0-xyz",
            "bytes=-0",
            "bytes=-",
            "bytes=100",
            "bytes=99999-100000",
        ] {
            let r = build_video_http_response(&mut f, 4096, &Method::GET, Some(bad));
            assert_eq!(
                r.status(),
                StatusCode::RANGE_NOT_SATISFIABLE,
                "expected 416 for {bad}"
            );
        }
    }

    #[test]
    fn validates_source_ids_urls_and_region_rects() {
        assert!(is_valid_source_id("screen:0"));
        assert!(is_valid_source_id("window:12345"));
        assert!(!is_valid_source_id("screen:abc"));
        assert!(!is_valid_source_id("../bad"));

        assert!(is_safe_https_url(
            "https://github.com/tahirshaikh744-design/rekzora"
        ));
        assert!(!is_safe_https_url("http://github.com"));
        assert!(!is_safe_https_url("https://evil.com\nheader"));
        assert!(!is_safe_https_url("https://user@evil.com"));
        assert!(!is_safe_https_url("file:///etc/passwd"));

        assert!(sanitize_region_rect(&json!({ "x": 10, "y": 20, "w": 200, "h": 150 })).is_some());
        assert!(sanitize_region_rect(&json!({ "x": -5, "y": 0, "w": 200, "h": 150 })).is_none());
        assert!(sanitize_region_rect(&json!({ "x": 0, "y": 0, "w": 5, "h": 5 })).is_none());
    }
}
