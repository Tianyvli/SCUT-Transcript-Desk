use crate::models::{
    AppConfig, AsrConfig, AsrEnvironmentStatus, CourseSession, Manifest, StorageInfo, StorageMode,
};
use std::fs;
use std::path::{Component, Path, PathBuf};

#[derive(Debug, Clone)]
pub struct AppPaths {
    pub mode: StorageMode,
    pub base_dir: PathBuf,
    pub config_file: PathBuf,
    pub manifest_file: PathBuf,
    pub courses_cache_file: PathBuf,
    pub webview_data_dir: PathBuf,
    pub tools_dir: PathBuf,
    pub models_dir: PathBuf,
    pub default_output_dir: String,
}

fn has_portable_marker(dir: &Path) -> bool {
    dir.join("config.json").is_file()
        || dir.join("portable").exists()
        || dir.join("portable.flag").exists()
        || dir.join("portable.txt").exists()
        || dir.join("state").join("manifest.json").is_file()
}

fn detect_dev_project_root(exe_dir: &Path) -> Option<PathBuf> {
    if !cfg!(debug_assertions) {
        return None;
    }
    // When running via `cargo run` / `tauri dev`, exe is at `<root>/src-tauri/target/debug/...`
    let mut cur = Some(exe_dir);
    for _ in 0..5 {
        if let Some(dir) = cur {
            if dir.join("src-tauri").is_dir() && dir.join("package.json").is_file() {
                return Some(dir.to_path_buf());
            }
            cur = dir.parent();
        }
    }
    std::env::current_dir().ok().and_then(|cwd| {
        if cwd.join("src-tauri").is_dir() {
            Some(cwd)
        } else {
            None
        }
    })
}

impl AppPaths {
    pub fn resolve() -> Self {
        let exe_dir = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|d| d.to_path_buf()))
            .or_else(|| std::env::current_dir().ok())
            .unwrap_or_else(|| PathBuf::from("."));

        let portable_candidate = detect_dev_project_root(&exe_dir).unwrap_or(exe_dir);

        if has_portable_marker(&portable_candidate) {
            return Self {
                mode: StorageMode::Portable,
                config_file: portable_candidate.join("config.json"),
                manifest_file: portable_candidate.join("state").join("manifest.json"),
                courses_cache_file: portable_candidate.join("state").join("courses-cache.json"),
                webview_data_dir: portable_candidate.join(".webview-data"),
                tools_dir: portable_candidate.join("tools"),
                models_dir: portable_candidate.join("models"),
                default_output_dir: "exports".to_string(),
                base_dir: portable_candidate,
            };
        }

        let app_data_root = dirs::data_local_dir()
            .unwrap_or_else(|| portable_candidate.clone())
            .join("SCUT-Transcript-Desk");

        let default_docs_export = dirs::document_dir()
            .unwrap_or_else(|| app_data_root.clone())
            .join("SCUT课次转写")
            .to_string_lossy()
            .to_string();

        Self {
            mode: StorageMode::AppData,
            config_file: app_data_root.join("config.json"),
            manifest_file: app_data_root.join("state").join("manifest.json"),
            courses_cache_file: app_data_root.join("state").join("courses-cache.json"),
            webview_data_dir: app_data_root.join("webview-data"),
            tools_dir: app_data_root.join("tools"),
            models_dir: app_data_root.join("models"),
            default_output_dir: default_docs_export,
            base_dir: app_data_root,
        }
    }

    pub fn resolve_output_dir(&self, raw_output_dir: &str) -> PathBuf {
        let trimmed = raw_output_dir.trim();
        let effective = if trimmed.is_empty() {
            &self.default_output_dir
        } else {
            trimmed
        };
        let path = PathBuf::from(effective);
        if path.is_absolute() {
            path
        } else {
            self.base_dir.join(path)
        }
    }

    pub fn load_config(&self) -> (AppConfig, bool) {
        if !self.config_file.is_file() {
            let mut cfg = AppConfig::default();
            cfg.output_dir = self.default_output_dir.clone();
            return (cfg, true);
        }
        match fs::read_to_string(&self.config_file) {
            Ok(raw) => {
                let clean = raw.trim_start_matches('\u{feff}');
                match serde_json::from_str::<AppConfig>(clean) {
                    Ok(mut cfg) => {
                        if cfg.output_dir.trim().is_empty() {
                            cfg.output_dir = self.default_output_dir.clone();
                        }
                        cfg.concurrency = cfg.effective_concurrency();
                        (cfg, false)
                    }
                    Err(_) => {
                        let mut cfg = AppConfig::default();
                        cfg.output_dir = self.default_output_dir.clone();
                        (cfg, false)
                    }
                }
            }
            Err(_) => {
                let mut cfg = AppConfig::default();
                cfg.output_dir = self.default_output_dir.clone();
                (cfg, false)
            }
        }
    }

    pub fn save_config(&self, config: &AppConfig) -> Result<(), String> {
        validate_config(config)?;
        if let Some(parent) = self.config_file.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("无法创建配置目录：{e}"))?;
        }
        let serialized = serde_json::to_string_pretty(config)
            .map_err(|e| format!("序列化配置失败：{e}"))?;
        let tmp = self.config_file.with_extension("json.tmp");
        fs::write(&tmp, format!("{serialized}\n")).map_err(|e| format!("写入配置失败：{e}"))?;
        fs::rename(&tmp, &self.config_file).map_err(|e| format!("保存配置失败：{e}"))?;
        Ok(())
    }

    pub fn storage_info(&self, config: &AppConfig, is_first_run: bool) -> StorageInfo {
        StorageInfo {
            mode: self.mode.clone(),
            base_dir: self.base_dir.to_string_lossy().to_string(),
            config_file: self.config_file.to_string_lossy().to_string(),
            manifest_file: self.manifest_file.to_string_lossy().to_string(),
            webview_data_dir: self.webview_data_dir.to_string_lossy().to_string(),
            resolved_output_dir: self
                .resolve_output_dir(&config.output_dir)
                .to_string_lossy()
                .to_string(),
            is_first_run,
        }
    }

    pub fn load_courses_cache(&self, fallback_manifest: &Manifest) -> Vec<CourseSession> {
        if let Ok(raw) = fs::read_to_string(&self.courses_cache_file) {
            let clean = raw.trim_start_matches('\u{feff}');
            if let Ok(list) = serde_json::from_str::<Vec<CourseSession>>(clean) {
                if !list.is_empty() {
                    return list;
                }
            }
        }
        // Fallback: reconstruct initial course library from existing manifest records
        courses_from_manifest(fallback_manifest)
    }

    pub fn save_courses_cache(&self, courses: &[CourseSession]) -> Result<(), String> {
        if let Some(parent) = self.courses_cache_file.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("无法创建缓存目录：{e}"))?;
        }
        let body = serde_json::to_string_pretty(courses)
            .map_err(|e| format!("序列化课表缓存失败：{e}"))?;
        let tmp = self.courses_cache_file.with_extension("json.tmp");
        fs::write(&tmp, format!("{body}\n")).map_err(|e| format!("写入课表缓存失败：{e}"))?;
        fs::rename(&tmp, &self.courses_cache_file).map_err(|e| format!("保存课表缓存失败：{e}"))?;
        Ok(())
    }

    pub fn clear_courses_cache(&self) {
        let _ = fs::remove_file(&self.courses_cache_file);
    }

    pub fn resolve_ffmpeg(&self, asr: &AsrConfig) -> Option<PathBuf> {
        if let Some(custom) = &asr.ffmpeg_path {
            let p = PathBuf::from(custom.trim());
            if !custom.trim().is_empty() && p.is_file() {
                return Some(p);
            }
        }
        let local = self.tools_dir.join("ffmpeg").join("ffmpeg.exe");
        if local.is_file() {
            return Some(local);
        }
        find_in_path("ffmpeg.exe")
    }

    pub fn resolve_whisper_cli(&self, asr: &AsrConfig) -> Option<PathBuf> {
        if let Some(custom) = &asr.whisper_cli_path {
            let p = PathBuf::from(custom.trim());
            if !custom.trim().is_empty() && p.is_file() {
                return Some(p);
            }
        }
        for name in ["whisper-cli.exe", "main.exe"] {
            let local = self.tools_dir.join("whisper").join(name);
            if local.is_file() {
                return Some(local);
            }
        }
        find_in_path("whisper-cli.exe")
    }

    pub fn resolve_model_file(&self, asr: &AsrConfig) -> Option<PathBuf> {
        if let Some(custom) = &asr.local_model_path {
            let p = PathBuf::from(custom.trim());
            if !custom.trim().is_empty() && p.is_file() {
                return Some(p);
            }
        }
        let fname = model_filename_for_id(&asr.local_model_id);
        let local = self.models_dir.join(fname);
        if local.is_file() {
            return Some(local);
        }
        None
    }

    pub fn asr_env_status(&self, asr: &AsrConfig) -> AsrEnvironmentStatus {
        let ffmpeg = self.resolve_ffmpeg(asr);
        let whisper = self.resolve_whisper_cli(asr);
        let whisper_vulkan = whisper
            .as_ref()
            .and_then(|p| p.parent())
            .map(|dir| dir.join("ggml-vulkan.dll").is_file())
            .unwrap_or(false);
        let model = self.resolve_model_file(asr);
        let model_size_bytes = model
            .as_ref()
            .and_then(|p| fs::metadata(p).ok().map(|m| m.len()));
        let cloud_ready = !asr.cloud_base_url.trim().is_empty()
            && !asr.cloud_api_key.trim().is_empty()
            && !asr.cloud_model.trim().is_empty();

        AsrEnvironmentStatus {
            ffmpeg_ready: ffmpeg.is_some(),
            ffmpeg_path: ffmpeg.map(|p| p.to_string_lossy().to_string()),
            whisper_ready: whisper.is_some(),
            whisper_path: whisper.map(|p| p.to_string_lossy().to_string()),
            whisper_vulkan,
            model_ready: model.is_some(),
            model_id: asr.local_model_id.clone(),
            model_path: model.map(|p| p.to_string_lossy().to_string()),
            model_size_bytes,
            cloud_ready,
            tools_dir: self.tools_dir.to_string_lossy().to_string(),
            models_dir: self.models_dir.to_string_lossy().to_string(),
        }
    }
}

pub fn model_filename_for_id(id: &str) -> &'static str {
    match id {
        "belle-large-v3-zh-punct-q8_0" => "ggml-belle-large-v3-zh-punct-q8_0.bin",
        "belle-large-v3-zh-punct-q5_0" => "ggml-belle-large-v3-zh-punct-q5_0.bin",
        "small-q5_1" => "ggml-small-q5_1.bin",
        "medium-q5_0" => "ggml-medium-q5_0.bin",
        "large-v3-q5_0" => "ggml-large-v3-q5_0.bin",
        "large-v3-turbo-q5_0" => "ggml-large-v3-turbo-q5_0.bin",
        _ => "ggml-belle-large-v3-zh-punct-q8_0.bin",
    }
}

pub fn model_download_urls(id: &str) -> Vec<String> {
    let fname = model_filename_for_id(id);
    let repo = match id {
        "belle-large-v3-zh-punct-q8_0" | "belle-large-v3-zh-punct-q5_0" => {
            "uosx/Belle-whisper-large-v3-zh-punct-ggml"
        }
        "small-q5_1" | "medium-q5_0" | "large-v3-q5_0" | "large-v3-turbo-q5_0" => {
            "ggerganov/whisper.cpp"
        }
        _ => "uosx/Belle-whisper-large-v3-zh-punct-ggml",
    };
    vec![
        format!("https://huggingface.co/{repo}/resolve/main/{fname}"),
        format!("https://hf-mirror.com/{repo}/resolve/main/{fname}"),
    ]
}

fn find_in_path(binary_name: &str) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        let candidate = dir.join(binary_name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

pub fn courses_from_manifest(manifest: &Manifest) -> Vec<CourseSession> {
    let mut sessions: Vec<CourseSession> = Vec::new();
    for (sub_id, item) in &manifest.items {
        let is_ai = matches!(item.source.as_deref(), Some("local_asr") | Some("cloud_asr"));
        sessions.push(CourseSession {
            sub_id: sub_id.clone(),
            course_id: None,
            course_title: item.course_title.clone(),
            sub_title: String::new(),
            course_date: item.course_date.clone(),
            sub_status: "6".to_string(),
            start_sec: None,
            export_status: if is_ai {
                "ai_exported".to_string()
            } else {
                "exported".to_string()
            },
            exported_file: Some(item.file.clone()),
            exported_at: Some(item.updated_at.clone()),
            source: item.source.clone(),
            ppt_status: "none".to_string(),
            ppt_file: None,
            ppt_page_count: None,
            ppt_exported_at: None,
        });
    }
    for (sub_id, rec) in &manifest.empty_checked {
        if manifest.items.contains_key(sub_id) {
            continue;
        }
        sessions.push(CourseSession {
            sub_id: sub_id.clone(),
            course_id: None,
            course_title: rec.course_title.clone(),
            sub_title: String::new(),
            course_date: rec.course_date.clone(),
            sub_status: "6".to_string(),
            start_sec: None,
            export_status: "empty_last_time".to_string(),
            exported_file: None,
            exported_at: Some(rec.checked_at.clone()),
            source: None,
            ppt_status: "none".to_string(),
            ppt_file: None,
            ppt_page_count: None,
            ppt_exported_at: None,
        });
    }
    sessions.sort_by(|a, b| {
        b.course_date
            .cmp(&a.course_date)
            .then_with(|| b.sub_id.cmp(&a.sub_id))
    });
    sessions
}

pub fn validate_config(config: &AppConfig) -> Result<(), String> {
    chrono::NaiveDate::parse_from_str(&config.start_date, "%Y-%m-%d")
        .map_err(|_| format!("起始日期格式无效（应为 YYYY-MM-DD）：{}", config.start_date))?;
    if let Some(end) = &config.end_date {
        let trimmed = end.trim();
        if !trimmed.is_empty() {
            chrono::NaiveDate::parse_from_str(trimmed, "%Y-%m-%d")
                .map_err(|_| format!("结束日期格式无效（应为 YYYY-MM-DD）：{trimmed}"))?;
        }
    }
    if config.output_dir.trim().is_empty() {
        return Err("输出目录不能为空".to_string());
    }
    url::Url::parse(config.base_url.trim())
        .map_err(|_| format!("平台地址无效：{}", config.base_url))?;
    Ok(())
}

pub fn resolve_safe_relative_file(
    output_dir: &Path,
    relative_path: &str,
    allowed_exts: &[&str],
) -> Result<PathBuf, String> {
    let normalized = relative_path.replace('\\', "/");
    let lower = normalized.to_lowercase();
    if normalized.is_empty() || !allowed_exts.iter().any(|ext| lower.ends_with(ext)) {
        return Err("无效的文件路径或不受支持的文件类型".to_string());
    }
    let rel = Path::new(&normalized);
    for comp in rel.components() {
        match comp {
            Component::Normal(_) => {}
            _ => return Err("路径包含非法段".to_string()),
        }
    }
    let canonical_root = fs::canonicalize(output_dir)
        .map_err(|e| format!("输出目录不存在或无法访问：{e}"))?;
    let target = canonical_root.join(rel);
    let canonical_target = fs::canonicalize(&target)
        .map_err(|e| format!("目标文件不存在或无法读取：{e}"))?;
    if !canonical_target.starts_with(&canonical_root) {
        return Err("目标路径超出输出目录范围".to_string());
    }
    Ok(canonical_target)
}

pub fn resolve_safe_relative_txt(output_dir: &Path, relative_path: &str) -> Result<PathBuf, String> {
    resolve_safe_relative_file(output_dir, relative_path, &[".txt"])
        .map_err(|_| "无效的文本文件路径".to_string())
}

pub fn resolve_safe_relative_pdf(output_dir: &Path, relative_path: &str) -> Result<PathBuf, String> {
    resolve_safe_relative_file(output_dir, relative_path, &[".pdf"])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{EmptyCheckRecord, ManifestItem};

    #[test]
    fn persists_sidebar_collapsed_and_courses_cache_with_manifest_fallback() {
        let temp = tempfile::tempdir().unwrap();
        let base = temp.path().to_path_buf();
        let paths = AppPaths {
            mode: StorageMode::Portable,
            config_file: base.join("config.json"),
            manifest_file: base.join("state").join("manifest.json"),
            courses_cache_file: base.join("state").join("courses-cache.json"),
            webview_data_dir: base.join(".webview-data"),
            tools_dir: base.join("tools"),
            models_dir: base.join("models"),
            default_output_dir: "exports".to_string(),
            base_dir: base,
        };

        let mut cfg = AppConfig::default();
        cfg.sidebar_collapsed = true;
        paths.save_config(&cfg).unwrap();
        let (reloaded_cfg, is_first) = paths.load_config();
        assert!(!is_first);
        assert!(reloaded_cfg.sidebar_collapsed);

        let mut manifest = Manifest::default();
        manifest.items.insert(
            "101".to_string(),
            ManifestItem {
                hash: "abc".to_string(),
                file: "机器学习/2026-10-13_机器学习_sub-101.txt".to_string(),
                course_title: "机器学习".to_string(),
                course_date: "2026-10-13".to_string(),
                updated_at: "2026-10-14T00:00:00Z".to_string(),
                source: None,
            },
        );
        manifest.empty_checked.insert(
            "102".to_string(),
            EmptyCheckRecord {
                course_title: "工程制图".to_string(),
                course_date: "2026-10-29".to_string(),
                checked_at: "2026-12-01T00:00:00Z".to_string(),
            },
        );

        // Without courses-cache.json, falls back to manifest items + empty_checked
        let fallback = paths.load_courses_cache(&manifest);
        assert_eq!(fallback.len(), 2);
        assert_eq!(fallback[0].sub_id, "102");
        assert_eq!(fallback[0].export_status, "empty_last_time");
        assert_eq!(fallback[1].sub_id, "101");
        assert_eq!(fallback[1].export_status, "exported");

        // Saving explicit courses cache overrides fallback
        let mut explicit = fallback.clone();
        explicit[0].sub_title = "2026-10-29第7-8节".to_string();
        paths.save_courses_cache(&explicit).unwrap();
        let loaded = paths.load_courses_cache(&manifest);
        assert_eq!(loaded[0].sub_title, "2026-10-29第7-8节");
    }
}
