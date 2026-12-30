pub mod api;
pub mod asr;
pub mod auth;
pub mod exporter;
pub mod models;
pub mod ppt;
pub mod storage;
pub mod sync;

use crate::exporter::{load_manifest, parse_transcript_document};
use crate::models::{
    today_shanghai, AppConfig, AsrEnvironmentStatus, AuthStatus, BootstrapInfo, CourseSession,
    ExportedFileEntry, MergePdfResult, TranscriptDocument,
};
use crate::storage::{
    resolve_safe_relative_file, resolve_safe_relative_pdf, resolve_safe_relative_txt, AppPaths,
};
use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tauri::{AppHandle, Manager, State, Theme, WebviewUrl, WebviewWindowBuilder, WindowEvent};

fn resolve_tauri_theme(theme: &str) -> Option<Theme> {
    match theme {
        "light" => Some(Theme::Light),
        "dark" => Some(Theme::Dark),
        _ => None,
    }
}
use tokio::sync::{Mutex, RwLock};

#[derive(Clone)]
pub struct AppState {
    pub paths: AppPaths,
    pub config: Arc<RwLock<AppConfig>>,
    pub is_first_run: Arc<AtomicBool>,
    pub cookie_header: Arc<RwLock<Option<String>>>,
    pub play_auth_user: Arc<RwLock<Option<api::PlayAuthUser>>>,
    pub auth_status: Arc<RwLock<AuthStatus>>,
    pub cached_courses: Arc<RwLock<Vec<CourseSession>>>,
    pub task_running: Arc<AtomicBool>,
    pub cancel_flag: Arc<AtomicBool>,
    pub download_running: Arc<AtomicBool>,
    pub download_cancel_flag: Arc<AtomicBool>,
    pub login_mutex: Arc<Mutex<()>>,
}

#[tauri::command]
async fn get_bootstrap_info(state: State<'_, AppState>) -> Result<BootstrapInfo, String> {
    let config = state.config.read().await.clone();
    let is_first_run = state.is_first_run.load(Ordering::SeqCst);
    let auth_status = state.auth_status.read().await.clone();
    Ok(BootstrapInfo {
        storage: state.paths.storage_info(&config, is_first_run),
        config,
        auth_status,
        today: today_shanghai(),
        app_version: env!("CARGO_PKG_VERSION").to_string(),
    })
}

#[tauri::command]
async fn save_config(
    app: AppHandle,
    state: State<'_, AppState>,
    mut config: AppConfig,
) -> Result<BootstrapInfo, String> {
    config.concurrency = config.effective_concurrency();
    config.asr.asr_concurrency = config.asr.asr_concurrency.clamp(1, 4);
    config.ppt_video_interval_secs = config.ppt_video_interval_secs.clamp(2, 30);
    state.paths.save_config(&config)?;
    if let Some(main_win) = app.get_webview_window("main") {
        let _ = main_win.set_theme(resolve_tauri_theme(&config.theme));
    }
    *state.config.write().await = config.clone();
    state.is_first_run.store(false, Ordering::SeqCst);
    let auth_status = state.auth_status.read().await.clone();
    Ok(BootstrapInfo {
        storage: state.paths.storage_info(&config, false),
        config,
        auth_status,
        today: today_shanghai(),
        app_version: env!("CARGO_PKG_VERSION").to_string(),
    })
}

#[tauri::command]
async fn check_auth(
    app: AppHandle,
    state: State<'_, AppState>,
    silent_refresh: bool,
) -> Result<AuthStatus, String> {
    Ok(auth::check_auth_status(&app, &state, silent_refresh).await)
}

#[tauri::command]
async fn start_login(
    app: AppHandle,
    state: State<'_, AppState>,
    switch_account: bool,
) -> Result<AuthStatus, String> {
    auth::open_login_window_and_wait(&app, &state, switch_account).await?;
    Ok(state.auth_status.read().await.clone())
}

#[tauri::command]
async fn logout(app: AppHandle, state: State<'_, AppState>) -> Result<AuthStatus, String> {
    *state.play_auth_user.write().await = None;
    auth::logout(&app, &state).await
}

#[tauri::command]
async fn get_cached_courses(state: State<'_, AppState>) -> Result<Vec<CourseSession>, String> {
    let config = state.config.read().await.clone();
    let output_dir = state.paths.resolve_output_dir(&config.output_dir);
    let manifest = load_manifest(&state.paths.manifest_file)?;
    let mut courses = state.cached_courses.read().await.clone();
    sync::annotate_sessions_with_manifest(&mut courses, &manifest, &output_dir);
    Ok(courses)
}

#[tauri::command]
async fn scan_courses(
    app: AppHandle,
    state: State<'_, AppState>,
    start_date: String,
    end_date: Option<String>,
) -> Result<Vec<CourseSession>, String> {
    sync::scan_courses_only(&app, &state, start_date, end_date).await
}

#[tauri::command]
async fn start_sync(
    app: AppHandle,
    state: State<'_, AppState>,
    start_date: String,
    end_date: Option<String>,
) -> Result<(), String> {
    sync::spawn_full_sync(app, state.inner().clone(), start_date, end_date)
}

#[tauri::command]
async fn export_selected(
    app: AppHandle,
    state: State<'_, AppState>,
    sessions: Vec<CourseSession>,
    force_overwrite: bool,
) -> Result<(), String> {
    sync::spawn_selected_export(app, state.inner().clone(), sessions, force_overwrite)
}

#[tauri::command]
async fn cancel_task(state: State<'_, AppState>) -> Result<(), String> {
    state.cancel_flag.store(true, Ordering::SeqCst);
    Ok(())
}

#[tauri::command]
async fn get_asr_env_status(state: State<'_, AppState>) -> Result<AsrEnvironmentStatus, String> {
    let config = state.config.read().await.clone();
    Ok(state.paths.asr_env_status(&config.asr))
}

#[tauri::command]
async fn download_asr_asset(
    app: AppHandle,
    state: State<'_, AppState>,
    asset: String,
) -> Result<(), String> {
    asr::spawn_download_asset(app, state.inner().clone(), asset)
}

#[tauri::command]
async fn cancel_asr_download(state: State<'_, AppState>) -> Result<(), String> {
    state.download_cancel_flag.store(true, Ordering::SeqCst);
    Ok(())
}

#[tauri::command]
async fn transcribe_sessions(
    app: AppHandle,
    state: State<'_, AppState>,
    sessions: Vec<CourseSession>,
) -> Result<(), String> {
    asr::spawn_transcribe_sessions(app, state.inner().clone(), sessions).await
}

#[tauri::command]
async fn transcribe_local_file(
    app: AppHandle,
    state: State<'_, AppState>,
    file_path: String,
    course_title: String,
    course_date: String,
    sub_title: String,
) -> Result<(), String> {
    asr::spawn_transcribe_local_file(
        app,
        state.inner().clone(),
        file_path,
        course_title,
        course_date,
        sub_title,
    )
    .await
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct MergePdfInputItem {
    relative_path: String,
    chapter_label: String,
}

#[tauri::command]
async fn export_ppt_sessions(
    app: AppHandle,
    state: State<'_, AppState>,
    sessions: Vec<CourseSession>,
    mode: String,
) -> Result<(), String> {
    ppt::spawn_export_ppt_sessions(app, state.inner().clone(), sessions, mode).await
}

#[tauri::command]
async fn merge_course_ppt_pdfs(
    state: State<'_, AppState>,
    course_title: String,
    items: Vec<MergePdfInputItem>,
    target_path: String,
) -> Result<MergePdfResult, String> {
    let config = state.config.read().await.clone();
    let output_dir = state.paths.resolve_output_dir(&config.output_dir);
    let pairs: Vec<(String, String)> = items
        .into_iter()
        .map(|it| (it.relative_path, it.chapter_label))
        .collect();
    let dest = std::path::PathBuf::from(target_path);
    tokio::task::spawn_blocking(move || {
        ppt::merge_course_ppt_pdfs_sync(&output_dir, &course_title, pairs, &dest)
    })
    .await
    .map_err(|e| format!("合并 PDF 任务异常：{e}"))?
}

#[tauri::command]
async fn open_exported_pdf(
    state: State<'_, AppState>,
    relative_path: String,
) -> Result<(), String> {
    let config = state.config.read().await.clone();
    let output_dir = state.paths.resolve_output_dir(&config.output_dir);
    let target = resolve_safe_relative_pdf(&output_dir, &relative_path)?;
    let raw_path = target.to_string_lossy().to_string();
    let clean_path = raw_path.strip_prefix(r"\\?\").unwrap_or(&raw_path);
    Command::new("explorer.exe")
        .arg(clean_path)
        .spawn()
        .map_err(|e| format!("无法用系统默认阅读器打开 PDF：{e}"))?;
    Ok(())
}

fn collect_txt_files(
    root: &Path,
    rel: &str,
    by_file: &HashMap<String, (String, String, String)>,
    out: &mut Vec<ExportedFileEntry>,
) -> Result<(), String> {
    let dir = if rel.is_empty() {
        root.to_path_buf()
    } else {
        root.join(rel)
    };
    let entries = match fs::read_dir(&dir) {
        Ok(e) => e,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(err) => return Err(format!("读取输出目录失败：{err}")),
    };

    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        let next_rel = if rel.is_empty() {
            name.clone()
        } else {
            format!("{rel}/{name}")
        };
        if path.is_dir() {
            collect_txt_files(root, &next_rel, by_file, out)?;
        } else if path.is_file() && name.to_lowercase().ends_with(".txt") {
            let meta = fs::metadata(&path).map_err(|e| format!("读取文件属性失败：{e}"))?;
            let modified = meta
                .modified()
                .ok()
                .map(|t| chrono::DateTime::<chrono::Utc>::from(t).to_rfc3339())
                .unwrap_or_default();

            let (course_title, sub_id, course_date) = if let Some((ct, sid, cd)) = by_file.get(&next_rel) {
                (ct.clone(), Some(sid.clone()), Some(cd.clone()))
            } else {
                let folder_title = next_rel
                    .split('/')
                    .next()
                    .filter(|_| next_rel.contains('/'))
                    .unwrap_or("未分类课程")
                    .to_string();
                let date_guess = if name.len() >= 10 && &name[4..5] == "-" && &name[7..8] == "-" {
                    Some(name[0..10].to_string())
                } else {
                    None
                };
                (folder_title, None, date_guess)
            };

            out.push(ExportedFileEntry {
                relative_path: next_rel,
                course_title,
                file_name: name,
                size: meta.len(),
                updated_at: modified,
                sub_id,
                course_date,
            });
        }
    }
    Ok(())
}

#[tauri::command]
async fn list_exported_files(state: State<'_, AppState>) -> Result<Vec<ExportedFileEntry>, String> {
    let config = state.config.read().await.clone();
    let output_dir = state.paths.resolve_output_dir(&config.output_dir);
    let manifest = load_manifest(&state.paths.manifest_file).unwrap_or_default();

    let mut by_file: HashMap<String, (String, String, String)> = HashMap::new();
    for (sub_id, item) in &manifest.items {
        by_file.insert(
            item.file.replace('\\', "/"),
            (
                item.course_title.clone(),
                sub_id.clone(),
                item.course_date.clone(),
            ),
        );
    }

    let mut files = Vec::new();
    collect_txt_files(&output_dir, "", &by_file, &mut files)?;
    files.sort_by(|a, b| {
        b.course_date
            .cmp(&a.course_date)
            .then_with(|| b.relative_path.cmp(&a.relative_path))
    });
    Ok(files)
}

#[tauri::command]
async fn read_transcript(
    state: State<'_, AppState>,
    relative_path: String,
) -> Result<TranscriptDocument, String> {
    let config = state.config.read().await.clone();
    let output_dir = state.paths.resolve_output_dir(&config.output_dir);
    let target = resolve_safe_relative_txt(&output_dir, &relative_path)?;
    let raw = fs::read_to_string(&target).map_err(|e| format!("读取转写文本失败：{e}"))?;
    Ok(parse_transcript_document(relative_path, target, &raw))
}

#[tauri::command]
async fn read_transcripts_batch(
    state: State<'_, AppState>,
    relative_paths: Vec<String>,
) -> Result<Vec<TranscriptDocument>, String> {
    let config = state.config.read().await.clone();
    let output_dir = state.paths.resolve_output_dir(&config.output_dir);
    let mut docs = Vec::with_capacity(relative_paths.len());
    for relative_path in relative_paths {
        let target = resolve_safe_relative_txt(&output_dir, &relative_path)?;
        let raw = fs::read_to_string(&target)
            .map_err(|e| format!("读取转写文本 {relative_path} 失败：{e}"))?;
        docs.push(parse_transcript_document(relative_path, target, &raw));
    }
    Ok(docs)
}

#[tauri::command]
async fn save_text_file(target_path: String, content: String) -> Result<(), String> {
    let path = Path::new(&target_path);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("无法创建目标目录：{e}"))?;
    }
    exporter::write_atomic_with_bom(path, &content)
}

#[tauri::command]
async fn reveal_in_explorer(
    state: State<'_, AppState>,
    relative_path: Option<String>,
) -> Result<(), String> {
    let config = state.config.read().await.clone();
    let output_dir = state.paths.resolve_output_dir(&config.output_dir);
    fs::create_dir_all(&output_dir).map_err(|e| format!("无法创建输出目录：{e}"))?;

    if let Some(rel) = relative_path.filter(|s| !s.trim().is_empty()) {
        let target = resolve_safe_relative_file(&output_dir, &rel, &[".txt", ".pdf"])?;
        let raw_path = target.to_string_lossy().to_string();
        let clean_path = raw_path.strip_prefix(r"\\?\").unwrap_or(&raw_path);
        Command::new("explorer.exe")
            .arg(format!("/select,{clean_path}"))
            .spawn()
            .map_err(|e| format!("打开资源管理器失败：{e}"))?;
    } else {
        Command::new("explorer.exe")
            .arg(&output_dir)
            .spawn()
            .map_err(|e| format!("打开输出目录失败：{e}"))?;
    }
    Ok(())
}

#[tauri::command]
async fn open_data_folder(state: State<'_, AppState>) -> Result<(), String> {
    fs::create_dir_all(&state.paths.base_dir).map_err(|e| format!("无法创建数据目录：{e}"))?;
    Command::new("explorer.exe")
        .arg(&state.paths.base_dir)
        .spawn()
        .map_err(|e| format!("打开数据目录失败：{e}"))?;
    Ok(())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let paths = AppPaths::resolve();
    let (config, is_first_run) = paths.load_config();
    let _ = fs::create_dir_all(&paths.webview_data_dir);

    let initial_theme = resolve_tauri_theme(&config.theme);

    let initial_manifest = load_manifest(&paths.manifest_file).unwrap_or_default();
    let initial_output_dir = paths.resolve_output_dir(&config.output_dir);
    let mut initial_courses = paths.load_courses_cache(&initial_manifest);
    sync::annotate_sessions_with_manifest(
        &mut initial_courses,
        &initial_manifest,
        &initial_output_dir,
    );

    let app_state = AppState {
        paths: paths.clone(),
        config: Arc::new(RwLock::new(config)),
        is_first_run: Arc::new(AtomicBool::new(is_first_run)),
        cookie_header: Arc::new(RwLock::new(None)),
        play_auth_user: Arc::new(RwLock::new(None)),
        auth_status: Arc::new(RwLock::new(AuthStatus::unknown())),
        cached_courses: Arc::new(RwLock::new(initial_courses)),
        task_running: Arc::new(AtomicBool::new(false)),
        cancel_flag: Arc::new(AtomicBool::new(false)),
        download_running: Arc::new(AtomicBool::new(false)),
        download_cancel_flag: Arc::new(AtomicBool::new(false)),
        login_mutex: Arc::new(Mutex::new(())),
    };

    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(app_state.clone())
        .setup(move |app| {
            let main_win = WebviewWindowBuilder::new(
                app,
                "main",
                WebviewUrl::App("index.html".into()),
            )
            .title("SCUT 课次转写台")
            .inner_size(1260.0, 800.0)
            .min_inner_size(940.0, 640.0)
            .center()
            .theme(initial_theme)
            .data_directory(paths.webview_data_dir.clone())
            .build()?;

            let app_handle = app.handle().clone();
            let close_state = app_state.clone();
            main_win.on_window_event(move |event| {
                if matches!(event, WindowEvent::Destroyed) {
                    close_state.cancel_flag.store(true, Ordering::SeqCst);
                    close_state.download_cancel_flag.store(true, Ordering::SeqCst);
                    if let Some(w) = app_handle.get_webview_window(auth::AUTH_LOGIN_LABEL) {
                        let _ = w.close();
                    }
                    if let Some(w) = app_handle.get_webview_window("auth-silent") {
                        let _ = w.close();
                    }
                    app_handle.exit(0);
                }
            });

            let _ = main_win.set_focus();
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_bootstrap_info,
            save_config,
            check_auth,
            start_login,
            logout,
            get_cached_courses,
            scan_courses,
            start_sync,
            export_selected,
            cancel_task,
            get_asr_env_status,
            download_asr_asset,
            cancel_asr_download,
            transcribe_sessions,
            transcribe_local_file,
            export_ppt_sessions,
            merge_course_ppt_pdfs,
            open_exported_pdf,
            list_exported_files,
            read_transcript,
            read_transcripts_batch,
            save_text_file,
            reveal_in_explorer,
            open_data_folder
        ])
        .run(tauri::generate_context!())
        .expect("启动 SCUT 课次转写台失败");
}
