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
    pub course_title: String,
    pub sub_title: String,
    pub course_date: String,
    pub sub_status: String,
    pub start_sec: Option<f64>,
    pub export_status: String,
    pub exported_file: Option<String>,
    pub exported_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ManifestItem {
    pub hash: String,
    pub file: String,
    pub course_title: String,
    pub course_date: String,
    pub updated_at: String,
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
