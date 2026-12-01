use crate::api::{build_http_client, probe_auth, ApiError};
use crate::models::AuthStatus;
use crate::AppState;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager, Url, WebviewUrl, WebviewWindow, WebviewWindowBuilder, WindowEvent};

pub const AUTH_LOGIN_LABEL: &str = "auth-login";
const AUTH_SILENT_LABEL: &str = "auth-silent";

pub fn extract_cookie_header(window: &WebviewWindow, base_url: &str) -> Result<String, String> {
    let base = base_url.trim_end_matches('/');
    let mut map: BTreeMap<String, String> = BTreeMap::new();

    for candidate in [
        format!("{base}/"),
        format!("{base}/courseapi/v2/course-live/get-my-course-day"),
    ] {
        if let Ok(url) = Url::parse(&candidate) {
            if let Ok(cookies) = window.cookies_for_url(url) {
                for c in cookies {
                    map.insert(c.name().to_string(), c.value().to_string());
                }
            }
        }
    }

    let header = map
        .into_iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join("; ");
    Ok(header)
}

pub async fn update_and_emit_auth(app: &AppHandle, state: &AppState, status: AuthStatus) {
    {
        let mut guard = state.auth_status.write().await;
        *guard = status.clone();
    }
    let _ = app.emit("auth-status-changed", status);
}

pub async fn check_auth_status(
    app: &AppHandle,
    state: &AppState,
    allow_silent_refresh: bool,
) -> AuthStatus {
    let config = state.config.read().await.clone();
    let base_url = config.base_url.clone();
    let client = match build_http_client(&base_url) {
        Ok(c) => c,
        Err(e) => {
            let s = AuthStatus::logged_out(e);
            update_and_emit_auth(app, state, s.clone()).await;
            return s;
        }
    };

    // 1. Try existing cookies from main window (shared WebView2 data_directory)
    if let Some(main_win) = app.get_webview_window("main") {
        if let Ok(cookie_header) = extract_cookie_header(&main_win, &base_url) {
            if !cookie_header.is_empty() {
                match probe_auth(&client, &base_url, &cookie_header).await {
                    Ok(()) => {
                        *state.cookie_header.write().await = Some(cookie_header);
                        let status = AuthStatus::logged_in("百步梯学堂已登录", None);
                        update_and_emit_auth(app, state, status.clone()).await;
                        return status;
                    }
                    Err(ApiError::Network(err)) => {
                        let status = AuthStatus::logged_out(format!("网络异常：{err}"));
                        update_and_emit_auth(app, state, status.clone()).await;
                        return status;
                    }
                    Err(_) => {
                        *state.cookie_header.write().await = None;
                    }
                }
            }
        }
    }

    // 2. Optionally attempt silent SSO refresh via hidden WebView2 window
    if allow_silent_refresh {
        if let Ok(cookie_header) = try_silent_refresh(app, state, &client, &base_url, &config.effective_login_url()).await {
            *state.cookie_header.write().await = Some(cookie_header);
            let status = AuthStatus::logged_in("已通过统一认证自动续期登录", None);
            update_and_emit_auth(app, state, status.clone()).await;
            return status;
        }
    }

    let status = AuthStatus::logged_out("未登录或会话已过期");
    update_and_emit_auth(app, state, status.clone()).await;
    status
}

async fn try_silent_refresh(
    app: &AppHandle,
    state: &AppState,
    client: &reqwest::Client,
    base_url: &str,
    login_url: &str,
) -> Result<String, String> {
    let parsed_login = Url::parse(login_url).map_err(|e| format!("无效登录地址：{e}"))?;
    let site_host = Url::parse(base_url)
        .ok()
        .and_then(|u| u.host_str().map(|s| s.to_lowercase()));

    if let Some(old) = app.get_webview_window(AUTH_SILENT_LABEL) {
        let _ = old.close();
        tokio::time::sleep(Duration::from_millis(120)).await;
    }

    let silent_win = WebviewWindowBuilder::new(app, AUTH_SILENT_LABEL, WebviewUrl::External(parsed_login))
        .title("静默续期")
        .inner_size(800.0, 600.0)
        .visible(false)
        .skip_taskbar(true)
        .data_directory(state.paths.webview_data_dir.clone())
        .build()
        .map_err(|e| format!("静默续期窗口创建失败：{e}"))?;

    let deadline = Instant::now() + Duration::from_secs(5);
    let mut last_cookie = String::new();
    let mut result = Err("需要手动登录".to_string());

    while Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(450)).await;
        let current_host = silent_win
            .url()
            .ok()
            .and_then(|u| u.host_str().map(|s| s.to_lowercase()));
        if current_host == site_host {
            if let Ok(cookie_header) = extract_cookie_header(&silent_win, base_url) {
                if !cookie_header.is_empty() && cookie_header != last_cookie {
                    last_cookie = cookie_header.clone();
                    if probe_auth(client, base_url, &cookie_header).await.is_ok() {
                        result = Ok(cookie_header);
                        break;
                    }
                }
            }
        }
    }

    let _ = silent_win.close();
    result
}

pub async fn open_login_window_and_wait(
    app: &AppHandle,
    state: &AppState,
    clear_existing: bool,
) -> Result<String, String> {
    // If a login window is already active and we are not switching accounts, focus it right away
    if !clear_existing {
        if let Some(existing) = app.get_webview_window(AUTH_LOGIN_LABEL) {
            let _ = existing.unminimize();
            let _ = existing.set_focus();
        }
    }

    // Serialize interactive login attempts so only one login watcher runs at a time
    let _login_guard = state.login_mutex.lock().await;

    // If another caller just completed login while we waited on the mutex, reuse the valid cookie
    if !clear_existing {
        if let Some(cookie) = state.cookie_header.read().await.clone() {
            if !cookie.is_empty() && state.auth_status.read().await.logged_in {
                return Ok(cookie);
            }
        }
    }

    let config = state.config.read().await.clone();
    let base_url = config.base_url.clone();
    let login_url_str = config.effective_login_url();
    let parsed_login = Url::parse(&login_url_str).map_err(|e| format!("无效登录地址：{e}"))?;
    let site_host = Url::parse(&base_url)
        .ok()
        .and_then(|u| u.host_str().map(|s| s.to_lowercase()));

    if clear_existing {
        *state.cookie_header.write().await = None;
        state.cached_courses.write().await.clear();
        state.paths.clear_courses_cache();
        if let Some(existing) = app.get_webview_window(AUTH_LOGIN_LABEL) {
            let _ = existing.close();
            tokio::time::sleep(Duration::from_millis(150)).await;
        }
        if let Some(main_win) = app.get_webview_window("main") {
            let _ = main_win.clear_all_browsing_data();
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    } else if let Some(existing) = app.get_webview_window(AUTH_LOGIN_LABEL) {
        let _ = existing.unminimize();
        let _ = existing.set_focus();
    }

    let client = build_http_client(&base_url)?;

    let closed_flag = Arc::new(AtomicBool::new(false));
    let auth_win = if let Some(existing) = app.get_webview_window(AUTH_LOGIN_LABEL) {
        let flag = closed_flag.clone();
        existing.on_window_event(move |event| {
            if matches!(event, WindowEvent::Destroyed | WindowEvent::CloseRequested { .. }) {
                flag.store(true, Ordering::SeqCst);
            }
        });
        existing
    } else {
        let win = WebviewWindowBuilder::new(app, AUTH_LOGIN_LABEL, WebviewUrl::External(parsed_login))
            .title("登录 — 华南理工大学百步梯学堂")
            .inner_size(1040.0, 740.0)
            .center()
            .data_directory(state.paths.webview_data_dir.clone())
            .build()
            .map_err(|e| format!("打开内置登录窗失败：{e}"))?;

        let flag = closed_flag.clone();
        win.on_window_event(move |event| {
            if matches!(event, WindowEvent::Destroyed | WindowEvent::CloseRequested { .. }) {
                flag.store(true, Ordering::SeqCst);
            }
        });
        win
    };

    update_and_emit_auth(
        app,
        state,
        AuthStatus::logging_in("请在弹出的官方登录窗完成认证，成功后将自动关闭"),
    )
    .await;

    let mut last_probed_cookie = String::new();
    let mut last_probe_time = Instant::now() - Duration::from_secs(10);

    loop {
        tokio::time::sleep(Duration::from_millis(650)).await;

        if closed_flag.load(Ordering::SeqCst) || app.get_webview_window(AUTH_LOGIN_LABEL).is_none() {
            update_and_emit_auth(app, state, AuthStatus::logged_out("已取消登录")).await;
            return Err("登录窗口已关闭，未完成登录。".to_string());
        }

        let current_host = auth_win
            .url()
            .ok()
            .and_then(|u| u.host_str().map(|s| s.to_lowercase()));

        if current_host == site_host {
            if let Ok(cookie_header) = extract_cookie_header(&auth_win, &base_url) {
                let should_probe = !cookie_header.is_empty()
                    && (cookie_header != last_probed_cookie
                        || last_probe_time.elapsed() >= Duration::from_millis(1800));

                if should_probe {
                    last_probed_cookie = cookie_header.clone();
                    last_probe_time = Instant::now();

                    if probe_auth(&client, &base_url, &cookie_header).await.is_ok() {
                        *state.cookie_header.write().await = Some(cookie_header.clone());
                        let _ = auth_win.close();
                        if let Some(main_win) = app.get_webview_window("main") {
                            let _ = main_win.unminimize();
                            let _ = main_win.set_focus();
                        }
                        update_and_emit_auth(
                            app,
                            state,
                            AuthStatus::logged_in("百步梯学堂已登录", None),
                        )
                        .await;
                        return Ok(cookie_header);
                    }
                }
            }
        }
    }
}

pub async fn logout(app: &AppHandle, state: &AppState) -> Result<AuthStatus, String> {
    *state.cookie_header.write().await = None;
    state.cached_courses.write().await.clear();
    state.paths.clear_courses_cache();
    if let Some(auth_win) = app.get_webview_window(AUTH_LOGIN_LABEL) {
        let _ = auth_win.close();
    }
    if let Some(silent_win) = app.get_webview_window(AUTH_SILENT_LABEL) {
        let _ = silent_win.close();
    }
    if let Some(main_win) = app.get_webview_window("main") {
        main_win
            .clear_all_browsing_data()
            .map_err(|e| format!("清除浏览器会话失败：{e}"))?;
    }
    let status = AuthStatus::logged_out("已退出当前账号");
    update_and_emit_auth(app, state, status.clone()).await;
    Ok(status)
}
