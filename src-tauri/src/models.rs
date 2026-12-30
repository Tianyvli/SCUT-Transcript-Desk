use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum StorageMode {
    Portable,
    AppData,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StorageInfo {
    pub mode: StorageMode,
    pub base_dir: String,
    pub config_file: String,
    pub manifest_file: String,
    pub webview_data_dir: String,
    pub resolved_output_dir: String,
    pub is_first_run: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AsrConfig {
    #[serde(default = "default_asr_engine")]
    pub engine: String, // "local" | "cloud"
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ffmpeg_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub whisper_cli_path: Option<String>,
    #[serde(default = "default_local_model_id")]
    pub local_model_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local_model_path: Option<String>,
    #[serde(default = "default_true")]
    pub use_gpu: bool,
    #[serde(default = "default_asr_concurrency")]
    pub asr_concurrency: usize,
    #[serde(default = "default_asr_language")]
    pub language: String,
    #[serde(default = "default_asr_prompt")]
    pub initial_prompt: String,
    #[serde(default = "default_cloud_provider")]
    pub cloud_provider: String, // "siliconflow" | "groq" | "openai" | "custom"
    #[serde(default = "default_cloud_base_url")]
    pub cloud_base_url: String,
    #[serde(default)]
    pub cloud_api_key: String,
    #[serde(default = "default_cloud_model")]
    pub cloud_model: String,
    #[serde(default = "default_cloud_chunk_seconds")]
    pub cloud_chunk_seconds: u64,
}

fn default_asr_engine() -> String {
    "local".to_string()
}

fn default_local_model_id() -> String {
    "belle-large-v3-zh-punct-q8_0".to_string()
}

fn default_true() -> bool {
    true
}

fn default_asr_concurrency() -> usize {
    2
}

fn default_asr_language() -> String {
    "zh".to_string()
}

fn default_asr_prompt() -> String {
    "以下是华南理工大学课堂讲授内容，请使用简体中文和规范标点符号，保留专业英文术语。".to_string()
}

fn default_cloud_provider() -> String {
    "siliconflow".to_string()
}

fn default_cloud_base_url() -> String {
    "https://api.siliconflow.cn/v1".to_string()
}

fn default_cloud_model() -> String {
    "FunAudioLLM/SenseVoiceSmall".to_string()
}

fn default_cloud_chunk_seconds() -> u64 {
    600
}

impl Default for AsrConfig {
    fn default() -> Self {
        Self {
            engine: default_asr_engine(),
            ffmpeg_path: None,
            whisper_cli_path: None,
            local_model_id: default_local_model_id(),
            local_model_path: None,
            use_gpu: true,
            asr_concurrency: default_asr_concurrency(),
            language: default_asr_language(),
            initial_prompt: default_asr_prompt(),
            cloud_provider: default_cloud_provider(),
            cloud_base_url: default_cloud_base_url(),
            cloud_api_key: String::new(),
            cloud_model: default_cloud_model(),
            cloud_chunk_seconds: default_cloud_chunk_seconds(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppConfig {
    #[serde(default = "default_base_url")]
    pub base_url: String,
    #[serde(default = "default_tenant_code")]
    pub tenant_code: String,
    #[serde(default = "default_start_date")]
    pub start_date: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_date: Option<String>,
    #[serde(default = "default_output_dir")]
    pub output_dir: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub login_url: Option<String>,
    #[serde(default = "default_theme")]
    pub theme: String,
    #[serde(default)]
    pub sidebar_collapsed: bool,
    #[serde(default = "default_concurrency")]
    pub concurrency: usize,
    #[serde(default)]
    pub asr: AsrConfig,
    #[serde(default)]
    pub ppt_global_dedup: bool,
    #[serde(default = "default_ppt_video_interval_secs")]
    pub ppt_video_interval_secs: u64,
    #[serde(flatten)]
    pub extra: HashMap<String, serde_json::Value>,
}

pub fn default_base_url() -> String {
    "https://video.jw.scut.edu.cn".to_string()
}

pub fn default_tenant_code() -> String {
    "21".to_string()
}

pub fn default_start_date() -> String {
    let today = today_shanghai();
    if let Ok(d) = chrono::NaiveDate::parse_from_str(&today, "%Y-%m-%d") {
        (d - chrono::Duration::days(30))
            .format("%Y-%m-%d")
            .to_string()
    } else {
        "2026-08-31".to_string()
    }
}

pub fn default_output_dir() -> String {
    "exports".to_string()
}

pub fn default_theme() -> String {
    "system".to_string()
}

pub fn default_concurrency() -> usize {
    5
}

pub fn default_ppt_video_interval_secs() -> u64 {
    5
}

pub fn default_ppt_status() -> String {
    "none".to_string()
}

pub fn today_shanghai() -> String {
    let tz = chrono::FixedOffset::east_opt(8 * 3600).expect("valid UTC+8 offset");
    chrono::Utc::now()
        .with_timezone(&tz)
        .format("%Y-%m-%d")
        .to_string()
}

impl AppConfig {
    pub fn effective_login_url(&self) -> String {
        if let Some(url) = &self.login_url {
            let trimmed = url.trim();
            if !trimmed.is_empty() {
                return trimmed.to_string();
            }
        }
        format!(
            "{}/?tenant_code={}",
            self.base_url.trim_end_matches('/'),
            self.tenant_code
        )
    }

    pub fn effective_concurrency(&self) -> usize {
        self.concurrency.clamp(1, 10)
    }
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            base_url: default_base_url(),
            tenant_code: default_tenant_code(),
            start_date: default_start_date(),
            end_date: None,
            output_dir: default_output_dir(),
            login_url: Some("https://video.jw.scut.edu.cn/?tenant_code=21".to_string()),
            theme: default_theme(),
            sidebar_collapsed: false,
            concurrency: default_concurrency(),
            asr: AsrConfig::default(),
            ppt_global_dedup: false,
            ppt_video_interval_secs: default_ppt_video_interval_secs(),
            extra: HashMap::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthStatus {
    pub state: String,
    pub logged_in: bool,
    pub message: String,
    pub account_hint: Option<String>,
    pub checked_at: Option<String>,
}

impl AuthStatus {
    pub fn unknown() -> Self {
        Self {
            state: "unknown".to_string(),
            logged_in: false,
            message: "正在检查登录态".to_string(),
            account_hint: None,
            checked_at: None,
        }
    }

    pub fn logged_out(msg: impl Into<String>) -> Self {
        Self {
            state: "logged_out".to_string(),
            logged_in: false,
            message: msg.into(),
            account_hint: None,
            checked_at: Some(chrono::Utc::now().to_rfc3339()),
        }
    }

    pub fn logged_in(msg: impl Into<String>, hint: Option<String>) -> Self {
        Self {
            state: "logged_in".to_string(),
            logged_in: true,
            message: msg.into(),
            account_hint: hint,
            checked_at: Some(chrono::Utc::now().to_rfc3339()),
        }
    }

    pub fn logging_in(msg: impl Into<String>) -> Self {
        Self {
            state: "logging_in".to_string(),
            logged_in: false,
            message: msg.into(),
            account_hint: None,
            checked_at: Some(chrono::Utc::now().to_rfc3339()),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BootstrapInfo {
    pub storage: StorageInfo,
    pub config: AppConfig,
    pub auth_status: AuthStatus,
    pub today: String,
    pub app_version: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CourseSession {
    pub sub_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub course_id: Option<String>,
    pub course_title: String,
    pub sub_title: String,
    pub course_date: String,
    pub sub_status: String,
    pub start_sec: Option<f64>,
    pub export_status: String,
    pub exported_file: Option<String>,
    pub exported_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    #[serde(default = "default_ppt_status")]
    pub ppt_status: String, // "none" | "exported" | "video_exported" | "empty_last_time" | "missing_file"
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ppt_file: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ppt_page_count: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ppt_exported_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PptManifestItem {
    pub file: String,
    pub course_title: String,
    pub course_date: String,
    pub page_count: usize,
    pub updated_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>, // "platform_ppt" | "video_frame"
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ManifestItem {
    pub hash: String,
    pub file: String,
    pub course_title: String,
    pub course_date: String,
    pub updated_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EmptyCheckRecord {
    pub course_title: String,
    pub course_date: String,
    pub checked_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Manifest {
    #[serde(default = "default_manifest_version")]
    pub version: u32,
    #[serde(default)]
    pub items: BTreeMap<String, ManifestItem>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub empty_checked: BTreeMap<String, EmptyCheckRecord>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub ppt_items: BTreeMap<String, PptManifestItem>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub ppt_empty_checked: BTreeMap<String, EmptyCheckRecord>,
}

fn default_manifest_version() -> u32 {
    1
}

impl Default for Manifest {
    fn default() -> Self {
        Self {
            version: 1,
            items: BTreeMap::new(),
            empty_checked: BTreeMap::new(),
            ppt_items: BTreeMap::new(),
            ppt_empty_checked: BTreeMap::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct SyncStats {
    pub scanned_days: usize,
    pub total_days: usize,
    pub course_count: usize,
    pub written_count: usize,
    pub unchanged_count: usize,
    pub empty_count: usize,
    pub failed_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncProgressPayload {
    pub running: bool,
    pub phase: String,
    pub current: usize,
    pub total: usize,
    pub message: String,
    pub stats: SyncStats,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncLogPayload {
    pub time: String,
    pub level: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportedFileEntry {
    pub relative_path: String,
    pub course_title: String,
    pub file_name: String,
    pub size: u64,
    pub updated_at: String,
    pub sub_id: Option<String>,
    pub course_date: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TranscriptLine {
    pub timestamp: String,
    pub seconds: u64,
    pub text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TranscriptDocument {
    pub relative_path: String,
    pub full_path: String,
    pub course_title: String,
    pub sub_title: String,
    pub course_date: String,
    pub sub_id: String,
    pub raw_content: String,
    pub lines: Vec<TranscriptLine>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AsrEnvironmentStatus {
    pub ffmpeg_ready: bool,
    pub ffmpeg_path: Option<String>,
    pub whisper_ready: bool,
    pub whisper_path: Option<String>,
    pub whisper_vulkan: bool,
    pub model_ready: bool,
    pub model_id: String,
    pub model_path: Option<String>,
    pub model_size_bytes: Option<u64>,
    pub cloud_ready: bool,
    pub tools_dir: String,
    pub models_dir: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AsrWorkerStatus {
    pub item_index: usize,
    pub title: String,
    pub stage: String,
    pub percent: u8,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AsrProgressPayload {
    pub running: bool,
    pub stage: String, // "idle" | "auth" | "replay" | "audio" | "transcribing" | "saving" | "done" | "cancelled" | "error"
    pub item_index: usize,
    pub item_total: usize,
    pub current_title: String,
    pub percent: u8,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prefetch_title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prefetch_message: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub active_workers: Vec<AsrWorkerStatus>,
    #[serde(default)]
    pub completed_count: usize,
    #[serde(default)]
    pub failed_count: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub failures: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadProgressPayload {
    pub asset: String, // "ffmpeg" | "whisper_vulkan" | "whisper_cpu" | "model:<id>"
    pub running: bool,
    pub downloaded: u64,
    pub total: u64,
    pub percent: u8,
    pub stage: String, // "downloading" | "extracting" | "done" | "cancelled" | "error"
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PptProgressPayload {
    pub running: bool,
    pub stage: String, // "idle" | "auth" | "fetching" | "downloading" | "extracting" | "dedup" | "building" | "done" | "cancelled" | "error"
    pub mode: String,  // "platform" | "video_fallback"
    pub item_index: usize,
    pub item_total: usize,
    pub current_title: String,
    pub percent: u8,
    pub message: String,
    #[serde(default)]
    pub completed_count: usize,
    #[serde(default)]
    pub skipped_count: usize,
    #[serde(default)]
    pub failed_count: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub failures: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MergePdfResult {
    pub output_path: String,
    pub session_count: usize,
    pub page_count: usize,
    pub size_bytes: u64,
}
