use crate::api::{build_http_client, get_transcription, list_courses, ApiError};
use crate::auth::{check_auth_status, open_login_window_and_wait};
use crate::exporter::{
    export_course, load_manifest, normalize_transcription, save_manifest, ExportOutcome,
};
use crate::models::{
    today_shanghai, CourseSession, Manifest, SyncLogPayload, SyncProgressPayload, SyncStats,
};
use crate::AppState;
use chrono::NaiveDate;
use futures::stream::{self, StreamExt};
use std::collections::HashSet;
use std::path::Path;
use std::sync::atomic::Ordering;
use tauri::{AppHandle, Emitter};

fn emit_log(app: &AppHandle, level: &str, message: impl Into<String>) {
    let payload = SyncLogPayload {
        time: chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
        level: level.to_string(),
        message: message.into(),
    };
    let _ = app.emit("sync-log", payload);
}

fn emit_progress(
    app: &AppHandle,
    running: bool,
    phase: &str,
    current: usize,
    total: usize,
    message: impl Into<String>,
    stats: &SyncStats,
) {
    let payload = SyncProgressPayload {
        running,
        phase: phase.to_string(),
        current,
        total,
        message: message.into(),
        stats: stats.clone(),
    };
    let _ = app.emit("sync-progress", payload);
}

pub fn build_date_range(start_str: &str, end_opt: Option<&str>) -> Result<Vec<String>, String> {
    let start = NaiveDate::parse_from_str(start_str.trim(), "%Y-%m-%d")
        .map_err(|_| format!("无效起始日期：{start_str}"))?;
    let end_effective = end_opt
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
        .unwrap_or_else(today_shanghai);
    let end = NaiveDate::parse_from_str(&end_effective, "%Y-%m-%d")
        .map_err(|_| format!("无效结束日期：{end_effective}"))?;

    if start > end {
        return Err("起始日期不能晚于结束日期".to_string());
    }
    let total_days = (end - start).num_days();
    if total_days > 400 {
        return Err("单次扫描时间跨度不能超过 400 天".to_string());
    }

    let mut dates = Vec::with_capacity((total_days + 1) as usize);
    let mut cursor = start;
    while cursor <= end {
        dates.push(cursor.format("%Y-%m-%d").to_string());
        cursor = cursor
            .succ_opt()
            .ok_or_else(|| "日期递增溢出".to_string())?;
    }
    Ok(dates)
}

pub fn annotate_sessions_with_manifest(
    sessions: &mut [CourseSession],
    manifest: &Manifest,
    output_dir: &Path,
) {
    for session in sessions.iter_mut() {
        if let Some(item) = manifest.items.get(&session.sub_id) {
            let file_path = output_dir.join(&item.file);
            let is_ai = matches!(item.source.as_deref(), Some("local_asr") | Some("cloud_asr"));
            if file_path.is_file() {
                session.export_status = if is_ai {
                    "ai_exported".to_string()
                } else {
                    "exported".to_string()
                };
                session.exported_file = Some(item.file.clone());
                session.exported_at = Some(item.updated_at.clone());
                session.source = item.source.clone();
            } else {
                session.export_status = "missing_file".to_string();
                session.exported_file = Some(item.file.clone());
                session.exported_at = Some(item.updated_at.clone());
                session.source = item.source.clone();
            }
        } else if let Some(empty_rec) = manifest.empty_checked.get(&session.sub_id) {
            session.export_status = "empty_last_time".to_string();
            session.exported_file = None;
            session.exported_at = Some(empty_rec.checked_at.clone());
            session.source = None;
        } else {
            session.export_status = "pending".to_string();
            session.exported_file = None;
            session.exported_at = None;
            session.source = None;
        }

        if let Some(ppt) = manifest.ppt_items.get(&session.sub_id) {
            let ppt_path = output_dir.join(&ppt.file);
            if ppt_path.is_file() {
                session.ppt_status = if ppt.source.as_deref() == Some("video_frame") {
                    "video_exported".to_string()
                } else {
                    "exported".to_string()
                };
                session.ppt_file = Some(ppt.file.clone());
                session.ppt_page_count = Some(ppt.page_count);
                session.ppt_exported_at = Some(ppt.updated_at.clone());
            } else {
                session.ppt_status = "missing_file".to_string();
                session.ppt_file = Some(ppt.file.clone());
                session.ppt_page_count = Some(ppt.page_count);
                session.ppt_exported_at = Some(ppt.updated_at.clone());
            }
        } else if let Some(empty_ppt) = manifest.ppt_empty_checked.get(&session.sub_id) {
            session.ppt_status = "empty_last_time".to_string();
            session.ppt_file = None;
            session.ppt_page_count = None;
            session.ppt_exported_at = Some(empty_ppt.checked_at.clone());
        } else {
            session.ppt_status = "none".to_string();
            session.ppt_file = None;
            session.ppt_page_count = None;
            session.ppt_exported_at = None;
        }
    }
}

async fn ensure_authenticated_cookie(
    app: &AppHandle,
    state: &AppState,
    stats: &SyncStats,
) -> Result<String, String> {
    if let Some(cookie) = state.cookie_header.read().await.clone() {
        if !cookie.is_empty() {
            return Ok(cookie);
        }
    }

    emit_progress(app, true, "auth", 0, 0, "正在校验百步梯学堂登录态...", stats);
    emit_log(app, "info", "正在校验百步梯学堂登录态...");
    let status = check_auth_status(app, state, true).await;
    if status.logged_in {
        if let Some(cookie) = state.cookie_header.read().await.clone() {
            emit_log(app, "success", "登录态有效，准备拉取课表数据。");
            return Ok(cookie);
        }
    }

    emit_progress(
        app,
        true,
        "auth",
        0,
        0,
        "等待在内置登录窗完成认证，完成后将自动继续...",
        stats,
    );
    emit_log(app, "warn", "当前未登录或会话已过期，正在打开官方登录窗...");
    let cookie = open_login_window_and_wait(app, state, false).await?;
    emit_log(app, "success", "登录成功，自动继续执行任务。");
    Ok(cookie)
}

async fn scan_date_range_internal(
    app: &AppHandle,
    state: &AppState,
    dates: &[String],
    mut cookie: String,
    stats: &mut SyncStats,
) -> Result<(Vec<CourseSession>, String), String> {
    let config = state.config.read().await.clone();
    let base_url = config.base_url.clone();
    let concurrency = config.effective_concurrency();
    let client = build_http_client(&base_url)?;
    let output_dir = state.paths.resolve_output_dir(&config.output_dir);

    stats.total_days = dates.len();
    emit_progress(
        app,
        true,
        "scanning",
        0,
        dates.len(),
        format!("正在并发扫描 {} 天的课表（并发 {}）...", dates.len(), concurrency),
        stats,
    );

    let mut all_completed: Vec<CourseSession> = Vec::new();
    let mut seen_ids: HashSet<String> = HashSet::new();
    let mut pending_dates: Vec<String> = dates.to_vec();
    let mut retried_after_auth = false;

    loop {
        let mut retry_dates: Vec<String> = Vec::new();
        let mut auth_failed = false;

        {
            let round_cookie = cookie.clone();
            let mut fetches = stream::iter(pending_dates.into_iter().map(|date| {
                let client = client.clone();
                let base_url = base_url.clone();
                let cookie = round_cookie.clone();
                async move {
                    let res = list_courses(&client, &base_url, &cookie, &date).await;
                    (date, res)
                }
            }))
            .buffer_unordered(concurrency);

            while let Some((date, result)) = fetches.next().await {
                if state.cancel_flag.load(Ordering::SeqCst) {
                    return Err("已取消任务".to_string());
                }

                match result {
                    Ok(courses) => {
                        stats.scanned_days += 1;
                        let completed: Vec<CourseSession> = courses
                            .into_iter()
                            .filter(|c| c.sub_status == "6")
                            .collect();
                        if !completed.is_empty() {
                            emit_log(
                                app,
                                "info",
                                format!("扫描 {date}：发现 {} 个已结束课次", completed.len()),
                            );
                        }
                        for course in completed {
                            if seen_ids.insert(course.sub_id.clone()) {
                                all_completed.push(course);
                            }
                        }
                        stats.course_count = all_completed.len();
                        emit_progress(
                            app,
                            true,
                            "scanning",
                            stats.scanned_days,
                            stats.total_days,
                            format!(
                                "已扫描 {}/{} 天，发现 {} 节已结束课次",
                                stats.scanned_days, stats.total_days, all_completed.len()
                            ),
                            stats,
                        );
                    }
                    Err(ApiError::AuthRequired(_)) => {
                        auth_failed = true;
                        retry_dates.push(date);
                    }
                    Err(err) => {
                        stats.scanned_days += 1;
                        stats.failed_count += 1;
                        emit_log(app, "warn", format!("扫描 {date} 失败：{err}"));
                    }
                }
            }
        }

        if auth_failed && !retried_after_auth {
            retried_after_auth = true;
            *state.cookie_header.write().await = None;
            emit_log(app, "warn", "扫描过程中登录态过期，正在弹出登录窗续期...");
            emit_progress(
                app,
                true,
                "auth",
                stats.scanned_days,
                stats.total_days,
                "登录态失效，请在新弹出的登录窗认证，完成后自动继续...",
                stats,
            );
            cookie = open_login_window_and_wait(app, state, false).await?;
            emit_log(app, "success", "重新登录成功，继续扫描剩余日期。");
            pending_dates = retry_dates;
            continue;
        } else if auth_failed {
            return Err("登录态验证失败，请尝试切换账号后重新登录。".to_string());
        }
        break;
    }

    // Sort newest first, then by sub_id descending
    all_completed.sort_by(|a, b| {
        b.course_date
            .cmp(&a.course_date)
            .then_with(|| b.sub_id.cmp(&a.sub_id))
    });

    let manifest = load_manifest(&state.paths.manifest_file)?;
    annotate_sessions_with_manifest(&mut all_completed, &manifest, &output_dir);

    *state.cached_courses.write().await = all_completed.clone();
    let _ = state.paths.save_courses_cache(&all_completed);
    Ok((all_completed, cookie))
}

pub async fn scan_courses_only(
    app: &AppHandle,
    state: &AppState,
    start_date: String,
    end_date: Option<String>,
) -> Result<Vec<CourseSession>, String> {
    if state
        .task_running
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return Err("已有扫描或导出任务正在运行".to_string());
    }
    state.cancel_flag.store(false, Ordering::SeqCst);

    let mut stats = SyncStats::default();
    let run_result: Result<Vec<CourseSession>, String> = async {
        let dates = build_date_range(&start_date, end_date.as_deref())?;
        let cookie = ensure_authenticated_cookie(app, state, &stats).await?;
        let (courses, _) = scan_date_range_internal(app, state, &dates, cookie, &mut stats).await?;
        emit_log(
            app,
            "success",
            format!(
                "课表加载完成：共扫描 {} 天，发现 {} 节已结束课次。",
                stats.scanned_days,
                courses.len()
            ),
        );
        emit_progress(
            app,
            false,
            "done",
            stats.total_days,
            stats.total_days,
            format!("课表已刷新：共 {} 节已结束课次", courses.len()),
            &stats,
        );
        Ok(courses)
    }
    .await;

    state.task_running.store(false, Ordering::SeqCst);

    if let Err(ref err) = run_result {
        let cancelled = state.cancel_flag.load(Ordering::SeqCst);
        emit_progress(
            app,
            false,
            if cancelled { "cancelled" } else { "error" },
            stats.scanned_days,
            stats.total_days,
            err.clone(),
            &stats,
        );
        emit_log(app, if cancelled { "warn" } else { "error" }, err.clone());
    }

    run_result
}

async fn export_sessions_internal(
    app: &AppHandle,
    state: &AppState,
    courses: Vec<CourseSession>,
    mut cookie: String,
    force_overwrite: bool,
    stats: &mut SyncStats,
) -> Result<(), String> {
    let config = state.config.read().await.clone();
    let base_url = config.base_url.clone();
    let concurrency = config.effective_concurrency();
    let client = build_http_client(&base_url)?;
    let output_dir = state.paths.resolve_output_dir(&config.output_dir);

    let mut manifest = load_manifest(&state.paths.manifest_file)?;
    let total_courses = courses.len();
    stats.course_count = total_courses;

    if total_courses == 0 {
        emit_log(app, "info", "当前范围内没有可导出的已结束课次。");
        return Ok(());
    }

    emit_progress(
        app,
        true,
        "exporting",
        0,
        total_courses,
        format!("正在获取并保存 {total_courses} 节课次的语音转写..."),
        stats,
    );

    let mut processed = 0usize;
    let mut pending_courses = courses;
    let mut retried_after_auth = false;

    loop {
        let mut retry_courses: Vec<CourseSession> = Vec::new();
        let mut auth_failed = false;

        {
            let round_cookie = cookie.clone();
            let mut fetches = stream::iter(pending_courses.into_iter().map(|course| {
                let client = client.clone();
                let base_url = base_url.clone();
                let cookie = round_cookie.clone();
                async move {
                    let res = get_transcription(&client, &base_url, &cookie, &course.sub_id).await;
                    (course, res)
                }
            }))
            .buffer_unordered(concurrency);

            while let Some((course, result)) = fetches.next().await {
                if state.cancel_flag.load(Ordering::SeqCst) {
                    let _ = save_manifest(&state.paths.manifest_file, &manifest);
                    return Err("已取消导出任务（已完成部分已安全保存）".to_string());
                }

                match result {
                    Ok(body) => {
                        processed += 1;
                        let segments = normalize_transcription(&body, course.start_sec);
                        match export_course(
                            &output_dir,
                            &mut manifest,
                            &course,
                            &segments,
                            force_overwrite,
                        ) {
                            Ok(ExportOutcome::Empty) => {
                                stats.empty_count += 1;
                            }
                            Ok(ExportOutcome::Unchanged(_)) => {
                                stats.unchanged_count += 1;
                            }
                            Ok(ExportOutcome::Written(file)) => {
                                stats.written_count += 1;
                                emit_log(
                                    app,
                                    "success",
                                    format!(
                                        "已保存：{} ({})",
                                        course.course_title,
                                        file.file_name()
                                            .and_then(|s| s.to_str())
                                            .unwrap_or_default()
                                    ),
                                );
                            }
                            Err(err) => {
                                stats.failed_count += 1;
                                emit_log(
                                    app,
                                    "error",
                                    format!("课次 {} 写入失败：{err}", course.sub_id),
                                );
                            }
                        }

                        emit_progress(
                            app,
                            true,
                            "exporting",
                            processed,
                            total_courses,
                            format!(
                                "已处理 {processed}/{total_courses} 节（新增/更新 {}，未变化 {}，暂无转写 {}）",
                                stats.written_count, stats.unchanged_count, stats.empty_count
                            ),
                            stats,
                        );
                    }
                    Err(ApiError::AuthRequired(_)) => {
                        auth_failed = true;
                        retry_courses.push(course);
                    }
                    Err(err) => {
                        processed += 1;
                        stats.failed_count += 1;
                        emit_log(
                            app,
                            "warn",
                            format!("课次 {}（{}）获取跳过：{err}", course.sub_id, course.course_title),
                        );
                    }
                }
            }
        }

        if auth_failed && !retried_after_auth {
            retried_after_auth = true;
            *state.cookie_header.write().await = None;
            let _ = save_manifest(&state.paths.manifest_file, &manifest);
            emit_log(app, "warn", "导出途中登录态过期，正在弹出登录窗续期...");
            emit_progress(
                app,
                true,
                "auth",
                processed,
                total_courses,
                "登录态失效，请完成认证以自动续跑剩余课次...",
                stats,
            );
            cookie = open_login_window_and_wait(app, state, false).await?;
            emit_log(app, "success", "重新登录成功，继续导出剩余课次。");
            pending_courses = retry_courses;
            continue;
        } else if auth_failed {
            let _ = save_manifest(&state.paths.manifest_file, &manifest);
            return Err("登录态验证失败，剩余课次未导出。".to_string());
        }

        break;
    }

    save_manifest(&state.paths.manifest_file, &manifest)?;

    // Refresh cached_courses annotations and persist to disk cache
    {
        let mut cached = state.cached_courses.write().await;
        annotate_sessions_with_manifest(&mut cached, &manifest, &output_dir);
        if !cached.is_empty() {
            let _ = state.paths.save_courses_cache(&cached);
        }
    }

    Ok(())
}

pub fn spawn_full_sync(
    app: AppHandle,
    state: AppState,
    start_date: String,
    end_date: Option<String>,
) -> Result<(), String> {
    if state
        .task_running
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return Err("已有扫描或导出任务正在运行".to_string());
    }
    state.cancel_flag.store(false, Ordering::SeqCst);

    tauri::async_runtime::spawn(async move {
        let mut stats = SyncStats::default();
        let result = async {
            let dates = build_date_range(&start_date, end_date.as_deref())?;
            let cookie = ensure_authenticated_cookie(&app, &state, &stats).await?;
            let (courses, cookie) =
                scan_date_range_internal(&app, &state, &dates, cookie, &mut stats).await?;
            export_sessions_internal(&app, &state, courses, cookie, false, &mut stats).await?;
            Ok::<(), String>(())
        }
        .await;

        state.task_running.store(false, Ordering::SeqCst);

        match result {
            Ok(()) => {
                let summary = format!(
                    "同步完成：共扫描 {} 节，新增/更新 {} 节，未变化 {} 节，暂无转写 {} 节{}",
                    stats.course_count,
                    stats.written_count,
                    stats.unchanged_count,
                    stats.empty_count,
                    if stats.failed_count > 0 {
                        format!("，跳过失败 {} 节", stats.failed_count)
                    } else {
                        String::new()
                    }
                );
                emit_log(&app, "success", summary.clone());
                emit_progress(
                    &app,
                    false,
                    "done",
                    stats.course_count,
                    stats.course_count,
                    summary,
                    &stats,
                );
            }
            Err(err) => {
                let cancelled = state.cancel_flag.load(Ordering::SeqCst);
                emit_log(&app, if cancelled { "warn" } else { "error" }, err.clone());
                emit_progress(
                    &app,
                    false,
                    if cancelled { "cancelled" } else { "error" },
                    0,
                    0,
                    err,
                    &stats,
                );
            }
        }
    });

    Ok(())
}

pub fn spawn_selected_export(
    app: AppHandle,
    state: AppState,
    sessions: Vec<CourseSession>,
    force_overwrite: bool,
) -> Result<(), String> {
    if sessions.is_empty() {
        return Err("请至少选择一节课次".to_string());
    }
    if state
        .task_running
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return Err("已有扫描或导出任务正在运行".to_string());
    }
    state.cancel_flag.store(false, Ordering::SeqCst);

    tauri::async_runtime::spawn(async move {
        let mut stats = SyncStats::default();
        let result = async {
            let cookie = ensure_authenticated_cookie(&app, &state, &stats).await?;
            export_sessions_internal(&app, &state, sessions, cookie, force_overwrite, &mut stats)
                .await
        }
        .await;

        state.task_running.store(false, Ordering::SeqCst);

        match result {
            Ok(()) => {
                let summary = format!(
                    "所选课次处理完成：共 {} 节，新增/更新 {} 节，未变化 {} 节，暂无转写 {} 节",
                    stats.course_count,
                    stats.written_count,
                    stats.unchanged_count,
                    stats.empty_count
                );
                emit_log(&app, "success", summary.clone());
                emit_progress(
                    &app,
                    false,
                    "done",
                    stats.course_count,
                    stats.course_count,
                    summary,
                    &stats,
                );
            }
            Err(err) => {
                let cancelled = state.cancel_flag.load(Ordering::SeqCst);
                emit_log(&app, if cancelled { "warn" } else { "error" }, err.clone());
                emit_progress(
                    &app,
                    false,
                    if cancelled { "cancelled" } else { "error" },
                    0,
                    0,
                    err,
                    &stats,
                );
            }
        }
    });

    Ok(())
}
