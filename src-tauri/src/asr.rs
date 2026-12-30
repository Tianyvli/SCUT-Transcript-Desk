use crate::api::{build_http_client, get_replay_stream, ApiError, PlayAuthUser, BROWSER_UA};
use crate::auth::{check_auth_status, open_login_window_and_wait};
use crate::exporter::{
    content_hash, export_course_with_source, format_timestamp, load_manifest, save_manifest,
    Segment,
};
use crate::models::{
    AsrConfig, AsrProgressPayload, AsrWorkerStatus, CourseSession, DownloadProgressPayload,
    SyncLogPayload,
};
use crate::storage::{model_download_urls, model_filename_for_id, AppPaths};
use crate::sync::annotate_sessions_with_manifest;
use crate::AppState;
use futures::StreamExt;
use regex::Regex;
use reqwest::multipart;
use serde_json::Value;
use std::collections::BTreeMap;
use std::fs;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex, OnceLock};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;
use tokio::sync::{mpsc, Mutex as AsyncMutex, RwLock};

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

#[cfg(windows)]
fn apply_no_window(cmd: &mut Command) {
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    cmd.creation_flags(CREATE_NO_WINDOW);
}

#[cfg(not(windows))]
fn apply_no_window(_cmd: &mut Command) {}

struct TempDirGuard(PathBuf);

impl TempDirGuard {
    fn create_in(parent: &Path, prefix: &str) -> Result<Self, String> {
        fs::create_dir_all(parent).map_err(|e| format!("无法创建临时目录：{e}"))?;
        let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = parent.join(format!("{prefix}-{}-{seq}", std::process::id()));
        fs::create_dir_all(&dir).map_err(|e| format!("无法创建任务工作目录：{e}"))?;
        Ok(Self(dir))
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn emit_log(app: &AppHandle, level: &str, message: impl Into<String>) {
    let payload = SyncLogPayload {
        time: chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
        level: level.to_string(),
        message: message.into(),
    };
    let _ = app.emit("sync-log", payload);
}

fn emit_asr_terminal(
    app: &AppHandle,
    stage: &str,
    total: usize,
    completed_count: usize,
    failed_count: usize,
    failures: Vec<String>,
    percent: u8,
    message: impl Into<String>,
) {
    let payload = AsrProgressPayload {
        running: false,
        stage: stage.to_string(),
        item_index: total,
        item_total: total,
        current_title: String::new(),
        percent: percent.min(100),
        message: message.into(),
        prefetch_title: None,
        prefetch_message: None,
        active_workers: Vec::new(),
        completed_count,
        failed_count,
        failures,
    };
    let _ = app.emit("asr-progress", payload);
}

fn emit_asr_simple(
    app: &AppHandle,
    running: bool,
    stage: &str,
    item_index: usize,
    item_total: usize,
    current_title: &str,
    percent: u8,
    message: impl Into<String>,
) {
    let payload = AsrProgressPayload {
        running,
        stage: stage.to_string(),
        item_index,
        item_total,
        current_title: current_title.to_string(),
        percent: percent.min(100),
        message: message.into(),
        prefetch_title: None,
        prefetch_message: None,
        active_workers: Vec::new(),
        completed_count: 0,
        failed_count: 0,
        failures: Vec::new(),
    };
    let _ = app.emit("asr-progress", payload);
}

#[derive(Debug, Clone)]
struct MultiWorkerProgressState {
    total: usize,
    fetch_stage: String,
    fetch_index: usize,
    fetch_title: String,
    fetch_percent: u8,
    fetch_message: String,
    prefetch_index: Option<usize>,
    prefetch_title: Option<String>,
    prefetch_message: Option<String>,
    active_workers: BTreeMap<usize, AsrWorkerStatus>,
    completed_count: usize,
    failed_count: usize,
    failures: Vec<String>,
}

impl MultiWorkerProgressState {
    fn new(total: usize) -> Self {
        Self {
            total,
            fetch_stage: "auth".to_string(),
            fetch_index: 0,
            fetch_title: String::new(),
            fetch_percent: 2,
            fetch_message: "准备开始...".to_string(),
            prefetch_index: None,
            prefetch_title: None,
            prefetch_message: None,
            active_workers: BTreeMap::new(),
            completed_count: 0,
            failed_count: 0,
            failures: Vec::new(),
        }
    }

    fn update_fetch(&mut self, idx: usize, title: &str, stage: &str, pct: u8, msg: String) {
        self.fetch_stage = stage.to_string();
        self.fetch_index = idx;
        self.fetch_title = title.to_string();
        self.fetch_percent = pct.min(100);
        self.fetch_message = msg.clone();
        if self.active_workers.is_empty() {
            self.prefetch_index = None;
            self.prefetch_title = None;
            self.prefetch_message = None;
        } else {
            self.prefetch_index = Some(idx);
            self.prefetch_title = Some(format!("{idx}/{} {title}", self.total));
            self.prefetch_message = Some(msg);
        }
    }

    fn set_prefetch_ready(&mut self, idx: usize, title: &str) {
        if !self.active_workers.is_empty() {
            self.prefetch_index = Some(idx);
            self.prefetch_title = Some(format!("{idx}/{} {title}", self.total));
            self.prefetch_message = Some("音频已提取就绪，等待识别槽位...".to_string());
        }
    }

    fn clear_prefetch(&mut self) {
        self.prefetch_index = None;
        self.prefetch_title = None;
        self.prefetch_message = None;
    }

    fn update_worker(&mut self, idx: usize, title: &str, stage: &str, pct: u8, msg: String) {
        self.active_workers.insert(
            idx,
            AsrWorkerStatus {
                item_index: idx,
                title: title.to_string(),
                stage: stage.to_string(),
                percent: pct.min(100),
                message: msg,
            },
        );
        if self.prefetch_index == Some(idx) {
            self.prefetch_index = None;
            self.prefetch_title = None;
            self.prefetch_message = None;
        }
    }

    fn complete_worker(&mut self, idx: usize, failure: Option<String>) {
        self.active_workers.remove(&idx);
        if let Some(reason) = failure {
            self.failed_count += 1;
            self.failures.push(reason);
        } else {
            self.completed_count += 1;
        }
    }

    fn record_producer_failure(&mut self, idx: usize, reason: String) {
        if self.prefetch_index == Some(idx) {
            self.prefetch_index = None;
            self.prefetch_title = None;
            self.prefetch_message = None;
        }
        self.failed_count += 1;
        self.failures.push(reason);
    }

    fn to_payload(&self, running: bool) -> AsrProgressPayload {
        let workers: Vec<AsrWorkerStatus> = self.active_workers.values().cloned().collect();
        let done_units = (self.completed_count + self.failed_count) as f64;

        if workers.is_empty() {
            let overall = if self.total > 0 {
                (((done_units * 100.0) + (self.fetch_percent as f64)) / (self.total as f64))
                    .round()
                    .clamp(1.0, 99.0) as u8
            } else {
                self.fetch_percent
            };
            return AsrProgressPayload {
                running,
                stage: self.fetch_stage.clone(),
                item_index: self.fetch_index,
                item_total: self.total,
                current_title: self.fetch_title.clone(),
                percent: if self.total == 1 {
                    self.fetch_percent
                } else {
                    overall
                },
                message: self.fetch_message.clone(),
                prefetch_title: None,
                prefetch_message: None,
                active_workers: Vec::new(),
                completed_count: self.completed_count,
                failed_count: self.failed_count,
                failures: self.failures.clone(),
            };
        }

        if workers.len() == 1 {
            let w = &workers[0];
            let overall = if self.total == 1 {
                w.percent
            } else {
                (((done_units * 100.0) + (w.percent as f64)) / (self.total as f64))
                    .round()
                    .clamp(1.0, 99.0) as u8
            };
            return AsrProgressPayload {
                running,
                stage: w.stage.clone(),
                item_index: w.item_index,
                item_total: self.total,
                current_title: w.title.clone(),
                percent: overall,
                message: w.message.clone(),
                prefetch_title: self.prefetch_title.clone(),
                prefetch_message: self.prefetch_message.clone(),
                active_workers: if self.total > 1 { workers } else { Vec::new() },
                completed_count: self.completed_count,
                failed_count: self.failed_count,
                failures: self.failures.clone(),
            };
        }

        let active_sum: f64 = workers.iter().map(|w| w.percent as f64).sum();
        let overall = if self.total > 0 {
            (((done_units * 100.0) + active_sum) / (self.total as f64))
                .round()
                .clamp(2.0, 99.0) as u8
        } else {
            50
        };
        let summary_msg = format!(
            "正在并行识别 {} 节课次（已完成 {}/{}）",
            workers.len(),
            self.completed_count,
            self.total
        );
        AsrProgressPayload {
            running,
            stage: "transcribing".to_string(),
            item_index: self.completed_count + self.failed_count + workers.len(),
            item_total: self.total,
            current_title: String::new(),
            percent: overall,
            message: summary_msg,
            prefetch_title: self.prefetch_title.clone(),
            prefetch_message: self.prefetch_message.clone(),
            active_workers: workers,
            completed_count: self.completed_count,
            failed_count: self.failed_count,
            failures: self.failures.clone(),
        }
    }
}

#[derive(Clone)]
struct ProgressTracker {
    app: AppHandle,
    inner: Arc<StdMutex<MultiWorkerProgressState>>,
}

impl ProgressTracker {
    fn new(app: AppHandle, total: usize) -> Self {
        Self {
            app,
            inner: Arc::new(StdMutex::new(MultiWorkerProgressState::new(total))),
        }
    }

    fn update_fetch(&self, idx: usize, title: &str, stage: &str, pct: u8, msg: impl Into<String>) {
        if let Ok(mut guard) = self.inner.lock() {
            guard.update_fetch(idx, title, stage, pct, msg.into());
            let _ = self.app.emit("asr-progress", guard.to_payload(true));
        }
    }

    fn set_prefetch_ready(&self, idx: usize, title: &str) {
        if let Ok(mut guard) = self.inner.lock() {
            guard.set_prefetch_ready(idx, title);
            if !guard.active_workers.is_empty() {
                let _ = self.app.emit("asr-progress", guard.to_payload(true));
            }
        }
    }

    fn clear_prefetch(&self) {
        if let Ok(mut guard) = self.inner.lock() {
            guard.clear_prefetch();
            if !guard.active_workers.is_empty() {
                let _ = self.app.emit("asr-progress", guard.to_payload(true));
            }
        }
    }

    fn update_recognize(
        &self,
        idx: usize,
        title: &str,
        stage: &str,
        pct: u8,
        msg: impl Into<String>,
    ) {
        if let Ok(mut guard) = self.inner.lock() {
            guard.update_worker(idx, title, stage, pct, msg.into());
            let _ = self.app.emit("asr-progress", guard.to_payload(true));
        }
    }

    fn complete_worker(&self, idx: usize, failure: Option<String>) {
        if let Ok(mut guard) = self.inner.lock() {
            guard.complete_worker(idx, failure);
            let _ = self.app.emit("asr-progress", guard.to_payload(true));
        }
    }

    fn record_producer_failure(&self, idx: usize, reason: String) {
        if let Ok(mut guard) = self.inner.lock() {
            guard.record_producer_failure(idx, reason);
            let _ = self.app.emit("asr-progress", guard.to_payload(true));
        }
    }

    fn snapshot_counts(&self) -> (usize, usize, Vec<String>) {
        if let Ok(guard) = self.inner.lock() {
            (
                guard.completed_count,
                guard.failed_count,
                guard.failures.clone(),
            )
        } else {
            (0, 0, Vec::new())
        }
    }
}

fn emit_download_progress(
    app: &AppHandle,
    asset: &str,
    running: bool,
    downloaded: u64,
    total: u64,
    stage: &str,
    message: impl Into<String>,
) {
    let percent = if total > 0 {
        ((downloaded as f64 / total as f64) * 100.0)
            .round()
            .clamp(0.0, 100.0) as u8
    } else if stage == "done" {
        100
    } else {
        0
    };
    let payload = DownloadProgressPayload {
        asset: asset.to_string(),
        running,
        downloaded,
        total,
        percent,
        stage: stage.to_string(),
        message: message.into(),
    };
    let _ = app.emit("asr-download-progress", payload);
}

fn whisper_progress_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"progress\s*=\s*(\d{1,3})%").unwrap())
}

fn ffmpeg_time_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?:out_)?time=(\d{2}:\d{2}:\d{2})").unwrap())
}

fn ffmpeg_duration_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"Duration:\s*(\d{2}):(\d{2}):(\d{2})(?:\.(\d+))?").unwrap())
}

pub fn parse_whisper_progress_percent(line: &str) -> Option<u8> {
    let caps = whisper_progress_regex().captures(line)?;
    caps.get(1)?.as_str().parse::<u8>().ok().map(|v| v.min(100))
}

pub fn parse_ffmpeg_time_str(line: &str) -> Option<String> {
    let caps = ffmpeg_time_regex().captures(line)?;
    Some(caps.get(1)?.as_str().to_string())
}

pub fn parse_ffmpeg_duration_secs(line: &str) -> Option<f64> {
    let caps = ffmpeg_duration_regex().captures(line)?;
    let h: f64 = caps.get(1)?.as_str().parse().ok()?;
    let m: f64 = caps.get(2)?.as_str().parse().ok()?;
    let s: f64 = caps.get(3)?.as_str().parse().ok()?;
    let frac = caps
        .get(4)
        .and_then(|d| format!("0.{}", d.as_str()).parse::<f64>().ok())
        .unwrap_or(0.0);
    Some(h * 3600.0 + m * 60.0 + s + frac)
}

fn hms_to_secs(ts: &str) -> f64 {
    ts.split(':')
        .filter_map(|p| p.parse::<f64>().ok())
        .fold(0.0, |acc, v| acc * 60.0 + v)
}

fn locate_wav_data_chunk(file: &mut fs::File) -> Option<(u64, u64)> {
    let mut header = [0u8; 12];
    file.read_exact(&mut header).ok()?;
    if &header[0..4] != b"RIFF" || &header[8..12] != b"WAVE" {
        return None;
    }
    let file_len = file.metadata().ok()?.len();
    let mut offset: u64 = 12;
    while offset + 8 <= file_len {
        let mut chunk_hdr = [0u8; 8];
        if file.read_exact(&mut chunk_hdr).is_err() {
            break;
        }
        let chunk_size = u32::from_le_bytes([
            chunk_hdr[4],
            chunk_hdr[5],
            chunk_hdr[6],
            chunk_hdr[7],
        ]) as u64;
        offset += 8;
        if &chunk_hdr[0..4] == b"data" {
            let effective = chunk_size.min(file_len.saturating_sub(offset));
            return Some((offset, effective));
        }
        let padded = chunk_size + (chunk_size % 2);
        offset += padded;
        if file.seek(SeekFrom::Start(offset)).is_err() {
            break;
        }
    }
    None
}

/// Reads the exact audio duration (seconds) of a 16kHz 16-bit mono PCM WAV file
/// directly from its RIFF `data` chunk (32,000 bytes/second).
pub fn wav_pcm16_16k_mono_duration_secs(path: &Path) -> Option<f64> {
    let mut file = fs::File::open(path).ok()?;
    let (_, data_bytes) = locate_wav_data_chunk(&mut file)?;
    Some((data_bytes as f64) / 32_000.0)
}

#[derive(Debug, Clone, Copy)]
pub struct WavAudioStats {
    pub duration_secs: f64,
    pub peak_db: f64,
    pub p95_rms_db: f64,
    pub active_secs: usize,
}

impl WavAudioStats {
    pub fn is_effectively_silent(&self) -> bool {
        if self.peak_db < -45.0 {
            return true;
        }
        if self.duration_secs >= 60.0 && self.p95_rms_db < -48.0 {
            let active_ratio = (self.active_secs as f64) / self.duration_secs.max(1.0);
            return self.active_secs < 15 || active_ratio < 0.01;
        }
        false
    }

    pub fn silence_reason(&self) -> String {
        if self.peak_db < -45.0 {
            format!(
                "录播全程静音（峰值 {:.1} dB，疑似节假日停课或未开麦），已自动跳过",
                self.peak_db
            )
        } else {
            format!(
                "录播无有效人声（95% 音量 {:.1} dB，有效发声仅 {} 秒，疑似节假日空教室或未开麦），已自动跳过",
                self.p95_rms_db, self.active_secs
            )
        }
    }
}

/// Scans a 16kHz 16-bit mono PCM WAV file (~50 ms for a 100-min lecture) in one
/// streaming pass, computing peak dBFS plus 1-second windowed RMS statistics so
/// isolated microphone clicks/pops cannot disguise an empty silent classroom.
pub fn analyze_wav_pcm16_activity(path: &Path) -> Option<WavAudioStats> {
    let mut file = fs::File::open(path).ok()?;
    let (data_start, data_bytes) = locate_wav_data_chunk(&mut file)?;
    file.seek(SeekFrom::Start(data_start)).ok()?;

    const SAMPLES_PER_SEC: usize = 16_000;
    let mut remaining = data_bytes as usize;
    let mut buf = vec![0u8; 65_536];
    let mut max_abs: i32 = 0;
    let mut total_samples: u64 = 0;
    let mut win_sq: f64 = 0.0;
    let mut win_count: usize = 0;
    let mut frame_rms_dbs: Vec<f64> = Vec::with_capacity((data_bytes as usize / 32_000) + 2);
    let mut active_secs: usize = 0;

    let push_window = |sq: f64, count: usize, frames: &mut Vec<f64>, active: &mut usize| {
        if count == 0 {
            return;
        }
        let rms = (sq / (count as f64)).sqrt() / 32_768.0;
        let db = if rms <= 1e-6 {
            -120.0
        } else {
            20.0 * rms.log10()
        };
        if db >= -45.0 {
            *active += 1;
        }
        frames.push(db);
    };

    while remaining > 0 {
        let to_read = remaining.min(buf.len());
        let n = file.read(&mut buf[..to_read]).ok()?;
        if n == 0 {
            break;
        }
        let usable = n - (n % 2);
        for pair in buf[..usable].chunks_exact(2) {
            let sample = i16::from_le_bytes([pair[0], pair[1]]) as i32;
            let a = sample.abs();
            if a > max_abs {
                max_abs = a;
            }
            let sf = sample as f64;
            win_sq += sf * sf;
            win_count += 1;
            total_samples += 1;
            if win_count >= SAMPLES_PER_SEC {
                push_window(win_sq, win_count, &mut frame_rms_dbs, &mut active_secs);
                win_sq = 0.0;
                win_count = 0;
            }
        }
        remaining -= n;
    }

    if win_count >= SAMPLES_PER_SEC / 10 || frame_rms_dbs.is_empty() {
        push_window(win_sq, win_count, &mut frame_rms_dbs, &mut active_secs);
    }

    let peak_db = if max_abs == 0 {
        -120.0
    } else {
        20.0 * ((max_abs as f64) / 32_768.0).log10()
    };

    frame_rms_dbs.sort_by(|a, b| a.total_cmp(b));
    let p95_rms_db = if frame_rms_dbs.is_empty() {
        -120.0
    } else {
        let idx = ((frame_rms_dbs.len() - 1) * 95) / 100;
        frame_rms_dbs[idx]
    };

    Some(WavAudioStats {
        duration_secs: (total_samples as f64) / (SAMPLES_PER_SEC as f64),
        peak_db,
        p95_rms_db,
        active_secs,
    })
}

pub fn wav_pcm16_peak_db(path: &Path) -> Option<f64> {
    analyze_wav_pcm16_activity(path).map(|s| s.peak_db)
}

fn cleanup_stale_asr_work_dirs(temp_root: &Path) {
    let my_prefix = format!(".asr-work-{}-", std::process::id());
    let Ok(entries) = fs::read_dir(temp_root) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if name.starts_with(".asr-work-") && !name.starts_with(&my_prefix) {
            let _ = fs::remove_dir_all(&path);
        }
    }
}

fn is_known_hallucination(text: &str) -> bool {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return true;
    }
    const BOILERPLATE: &[&str] = &[
        "字幕志愿者",
        "amara.org",
        "请不吝点赞",
        "优优独播剧场",
        "中文字幕由",
        "字幕制作",
        "字幕提供",
        "感谢您的观看",
        "感谢您的收看",
        "谢谢大家的观看",
        "明镜需要您的支持",
        "明镜与点点",
        "欢迎收看订阅",
        "请点击订阅",
        "我们下期见",
        "订阅转发",
    ];
    let lower = trimmed.to_lowercase();
    if trimmed.chars().count() <= 40 && BOILERPLATE.iter().any(|k| lower.contains(k)) {
        return true;
    }
    let parts: Vec<&str> = trimmed.split_whitespace().collect();
    if parts.len() >= 3 && parts.iter().all(|p| *p == parts[0]) {
        return true;
    }
    false
}

/// Drops known Whisper silence-window boilerplate and runs of 3+ consecutive
/// identical segments while keeping all genuine speech timestamps untouched.
pub fn filter_asr_hallucinations(segments: Vec<Segment>) -> Vec<Segment> {
    let filtered: Vec<Segment> = segments
        .into_iter()
        .filter(|s| !is_known_hallucination(&s.text))
        .collect();

    let mut out: Vec<Segment> = Vec::with_capacity(filtered.len());
    let mut i = 0;
    while i < filtered.len() {
        let mut j = i + 1;
        while j < filtered.len() && filtered[j].text == filtered[i].text {
            j += 1;
        }
        let run_len = j - i;
        if run_len >= 3 && filtered[i].text.chars().count() <= 24 {
            // Classic Whisper silence-loop hallucination: drop the stuck loop
        } else {
            out.extend_from_slice(&filtered[i..j]);
        }
        i = j;
    }
    out
}

pub fn read_whisper_json_lossy(json_path: &Path) -> Result<Value, String> {
    let raw_bytes = fs::read(json_path)
        .map_err(|e| format!("读取 whisper-cli 输出 JSON 失败：{e}"))?;
    let lossy = String::from_utf8_lossy(&raw_bytes);
    let trimmed = lossy.trim_start_matches('\u{FEFF}');
    if let Ok(parsed) = serde_json::from_str::<Value>(trimmed) {
        return Ok(parsed);
    }
    let sanitized: String = trimmed
        .chars()
        .filter(|&c| c == '\n' || c == '\r' || c == '\t' || !c.is_control())
        .collect();
    serde_json::from_str::<Value>(&sanitized)
        .map_err(|e| format!("解析 whisper-cli 输出失败：{e}"))
}

pub fn parse_whisper_json_segments(body: &Value) -> Vec<Segment> {
    let Some(items) = body.get("transcription").and_then(|v| v.as_array()) else {
        return Vec::new();
    };
    let mut out: Vec<Segment> = Vec::with_capacity(items.len());
    for item in items {
        let text = item
            .get("text")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .replace('\u{FFFD}', "")
            .trim()
            .to_string();
        if text.is_empty() {
            continue;
        }
        let start_ms = item
            .get("offsets")
            .and_then(|o| o.get("from"))
            .and_then(|v| v.as_f64());
        let end_ms = item
            .get("offsets")
            .and_then(|o| o.get("to"))
            .and_then(|v| v.as_f64());
        let start = start_ms.map(|ms| (ms / 1000.0).max(0.0));
        let end = end_ms.map(|ms| (ms / 1000.0).max(0.0));

        if let Some(prev) = out.last() {
            if prev.text == text && prev.start == start {
                continue;
            }
        }
        out.push(Segment { start, end, text });
    }
    filter_asr_hallucinations(out)
}

pub fn parse_cloud_transcription_response(body: &Value, chunk_offset_sec: f64) -> Vec<Segment> {
    if let Some(segments) = body.get("segments").and_then(|v| v.as_array()) {
        let mut out = Vec::with_capacity(segments.len());
        for seg in segments {
            let text = seg
                .get("text")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_string();
            if text.is_empty() {
                continue;
            }
            let local_start = seg.get("start").and_then(|v| v.as_f64()).unwrap_or(0.0);
            let local_end = seg.get("end").and_then(|v| v.as_f64());
            out.push(Segment {
                start: Some((chunk_offset_sec + local_start).max(0.0)),
                end: local_end.map(|e| (chunk_offset_sec + e).max(0.0)),
                text,
            });
        }
        if !out.is_empty() {
            return filter_asr_hallucinations(out);
        }
    }

    if let Some(full_text) = body.get("text").and_then(|v| v.as_str()) {
        let trimmed = full_text.trim();
        if !trimmed.is_empty() {
            let mut out = Vec::new();
            let mut buf = String::new();
            for ch in trimmed.chars() {
                buf.push(ch);
                if matches!(ch, '。' | '！' | '？' | '\n') && buf.chars().count() >= 18 {
                    let s = buf.trim().to_string();
                    if !s.is_empty() {
                        out.push(Segment {
                            start: Some(chunk_offset_sec),
                            end: None,
                            text: s,
                        });
                    }
                    buf.clear();
                }
            }
            let tail = buf.trim().to_string();
            if !tail.is_empty() {
                out.push(Segment {
                    start: Some(chunk_offset_sec),
                    end: None,
                    text: tail,
                });
            }
            return filter_asr_hallucinations(out);
        }
    }
    Vec::new()
}

fn validate_asr_prereqs(
    paths: &AppPaths,
    asr: &AsrConfig,
) -> Result<(PathBuf, Option<(PathBuf, PathBuf)>), String> {
    let ffmpeg = paths.resolve_ffmpeg(asr).ok_or_else(|| {
        "尚未安装 ffmpeg：请前往「设置 → 语音识别」一键下载或手动指定 ffmpeg.exe。".to_string()
    })?;

    if asr.engine == "cloud" {
        if asr.cloud_base_url.trim().is_empty()
            || asr.cloud_api_key.trim().is_empty()
            || asr.cloud_model.trim().is_empty()
        {
            return Err(
                "云端语音识别配置不完整：请前往「设置 → 语音识别」填写 Base URL、API Key 与模型名称。"
                    .to_string(),
            );
        }
        return Ok((ffmpeg, None));
    }

    let whisper_cli = paths.resolve_whisper_cli(asr).ok_or_else(|| {
        "尚未安装 whisper.cpp 推理引擎：请前往「设置 → 语音识别」一键下载 Vulkan 或 CPU 版本。"
            .to_string()
    })?;
    let model_file = paths.resolve_model_file(asr).ok_or_else(|| {
        format!(
            "尚未下载语音模型 ({})：请前往「设置 → 语音识别」一键下载或手动选择 .bin 模型文件。",
            asr.local_model_id
        )
    })?;
    Ok((ffmpeg, Some((whisper_cli, model_file))))
}

struct FfmpegExtractStats {
    expected_duration_sec: Option<f64>,
    extracted_duration_sec: f64,
    succeeded: bool,
    error_tail: String,
}

async fn run_ffmpeg_extract_once(
    tracker: &ProgressTracker,
    cancel_flag: &AtomicBool,
    ffmpeg_path: &Path,
    input: &str,
    is_remote: bool,
    seek_secs: Option<f64>,
    prior_extracted_secs: f64,
    known_total_secs: Option<f64>,
    cookie_header: Option<&str>,
    referer: Option<&str>,
    output_args: &[String],
    item_index: usize,
    title: &str,
) -> Result<FfmpegExtractStats, String> {
    let mut cmd = Command::new(ffmpeg_path);
    apply_no_window(&mut cmd);
    cmd.arg("-hide_banner")
        .arg("-loglevel")
        .arg("info")
        .arg("-nostats")
        .arg("-progress")
        .arg("pipe:2");

    if is_remote {
        cmd.arg("-protocol_whitelist")
            .arg("file,http,https,tcp,tls,crypto")
            .arg("-rw_timeout")
            .arg("20000000")
            .arg("-icy")
            .arg("0")
            .arg("-user_agent")
            .arg(BROWSER_UA);
        if let Some(r) = referer.filter(|s| !s.is_empty()) {
            cmd.arg("-referer").arg(r);
        }
        if let Some(c) = cookie_header.filter(|s| !s.is_empty()) {
            cmd.arg("-headers").arg(format!("Cookie: {c}\r\n"));
        }
    }

    if let Some(ss) = seek_secs.filter(|s| *s > 0.5) {
        cmd.arg("-ss").arg(format!("{ss:.2}"));
    }

    cmd.arg("-i").arg(input);
    for arg in output_args {
        cmd.arg(arg);
    }
    cmd.stdout(Stdio::null()).stderr(Stdio::piped());

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("启动 ffmpeg 失败：{e}"))?;

    let stderr = child
        .stderr
        .take()
        .ok_or_else(|| "无法读取 ffmpeg 输出".to_string())?;
    let mut reader = BufReader::new(stderr);
    let mut line_buf: Vec<u8> = Vec::new();
    let mut err_lines: Vec<String> = Vec::new();
    let mut last_emit = Instant::now() - Duration::from_secs(1);
    let mut last_progress_at = Instant::now();
    let mut expected_duration_sec = known_total_secs;
    let mut extracted_duration_sec = 0.0f64;
    let mut stalled = false;

    loop {
        if cancel_flag.load(Ordering::SeqCst) {
            let _ = child.kill().await;
            return Err("已取消语音识别任务".to_string());
        }

        line_buf.clear();
        tokio::select! {
            read_res = reader.read_until(b'\n', &mut line_buf) => {
                match read_res {
                    Ok(0) => break,
                    Ok(_) => {
                        let line = String::from_utf8_lossy(&line_buf)
                            .trim_end_matches(&['\r', '\n'][..])
                            .to_string();
                        if expected_duration_sec.is_none() {
                            if let Some(dur) = parse_ffmpeg_duration_secs(&line) {
                                if dur > 0.0 {
                                    expected_duration_sec = Some(dur);
                                }
                            }
                        }
                        if let Some(ts) = parse_ffmpeg_time_str(&line) {
                            let part_secs = hms_to_secs(&ts);
                            if part_secs > extracted_duration_sec {
                                extracted_duration_sec = part_secs;
                                last_progress_at = Instant::now();
                            }
                            if last_emit.elapsed() >= Duration::from_millis(350) {
                                last_emit = Instant::now();
                                let cumulative = prior_extracted_secs + extracted_duration_sec;
                                let cum_str = format_timestamp(Some(cumulative));
                                let (pct, msg) = if let Some(exp) = expected_duration_sec.filter(|d| *d > 1.0) {
                                    let ratio = (cumulative / exp).clamp(0.0, 1.0);
                                    let p = (10.0 + ratio * 14.0).round() as u8;
                                    let total_str = format_timestamp(Some(exp));
                                    (p, format!("正在提取课程音频（{cum_str} / {total_str}）..."))
                                } else {
                                    let p = (10 + ((cumulative as u64) / 400).min(14)) as u8;
                                    (p, format!("正在提取课程音频（已处理至 {cum_str}）..."))
                                };
                                tracker.update_fetch(item_index, title, "audio", pct, msg);
                            }
                        } else if !line.trim().is_empty()
                            && (line.contains("Error")
                                || line.contains("error")
                                || line.contains("HTTP")
                                || line.contains("Invalid")
                                || line.contains("Failed")
                                || line.contains("Premature")
                                || line.contains("EOF"))
                        {
                            err_lines.push(line);
                            if err_lines.len() > 6 {
                                err_lines.remove(0);
                            }
                        }
                    }
                    Err(_) => break,
                }
            }
            _ = tokio::time::sleep(Duration::from_millis(200)) => {
                if cancel_flag.load(Ordering::SeqCst) {
                    let _ = child.kill().await;
                    return Err("已取消语音识别任务".to_string());
                }
                if is_remote && last_progress_at.elapsed() >= Duration::from_secs(30) {
                    stalled = true;
                    let _ = child.kill().await;
                    err_lines.push("音频流拉取停滞超过 30 秒，已触发自动断点续传".to_string());
                    break;
                }
            }
        }
    }

    let status = child
        .wait()
        .await
        .map_err(|e| format!("等待 ffmpeg 结束失败：{e}"))?;

    Ok(FfmpegExtractStats {
        expected_duration_sec,
        extracted_duration_sec,
        succeeded: !stalled && status.success(),
        error_tail: err_lines.join(" | "),
    })
}

async fn concat_wav_parts(
    ffmpeg_path: &Path,
    work_dir: &Path,
    parts: &[PathBuf],
    output_wav: &Path,
) -> Result<(), String> {
    if parts.len() == 1 {
        if output_wav.exists() {
            let _ = fs::remove_file(output_wav);
        }
        fs::rename(&parts[0], output_wav).map_err(|e| format!("保存提取音频失败：{e}"))?;
        return Ok(());
    }

    let list_path = work_dir.join("concat_list.txt");
    let mut list_body = String::new();
    for p in parts {
        let name = p
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or_else(|| "无效音频分段文件名".to_string())?;
        list_body.push_str(&format!("file '{name}'\n"));
    }
    fs::write(&list_path, list_body).map_err(|e| format!("写入音频拼接清单失败：{e}"))?;

    let mut cmd = Command::new(ffmpeg_path);
    apply_no_window(&mut cmd);
    cmd.current_dir(work_dir)
        .arg("-hide_banner")
        .arg("-loglevel")
        .arg("error")
        .arg("-f")
        .arg("concat")
        .arg("-safe")
        .arg("0")
        .arg("-i")
        .arg("concat_list.txt")
        .arg("-c")
        .arg("copy")
        .arg("-y")
        .arg(
            output_wav
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("input.wav"),
        )
        .stdout(Stdio::null())
        .stderr(Stdio::piped());

    let output = cmd
        .output()
        .await
        .map_err(|e| format!("拼接续传音频失败：{e}"))?;
    if !output.status.success() {
        let err = String::from_utf8_lossy(&output.stderr);
        return Err(format!("拼接续传音频失败：{err}"));
    }
    Ok(())
}

fn make_relative_path(from_dir: &Path, target: &Path) -> Option<PathBuf> {
    let from_comps: Vec<_> = from_dir.components().collect();
    let to_comps: Vec<_> = target.components().collect();
    let mut common = 0usize;
    while common < from_comps.len()
        && common < to_comps.len()
        && from_comps[common] == to_comps[common]
    {
        common += 1;
    }
    if common == 0 {
        return None;
    }
    let mut rel = PathBuf::new();
    for _ in common..from_comps.len() {
        rel.push("..");
    }
    for comp in &to_comps[common..] {
        rel.push(comp.as_os_str());
    }
    Some(rel)
}

/// whisper-cli.exe on Windows uses ANSI (GBK on zh-CN) argv while ggml expects UTF-8 paths.
/// Resolving to an ASCII-only relative path from `work_dir` (or a temporary hardlink inside
/// `work_dir`) guarantees 100% reliability even when the app lives under Chinese folders.
fn prepare_ascii_model_arg(work_dir: &Path, model_file: &Path) -> Result<PathBuf, String> {
    if let Some(rel) = make_relative_path(work_dir, model_file) {
        if rel.to_string_lossy().is_ascii() {
            return Ok(rel);
        }
    }
    if model_file.to_string_lossy().is_ascii() {
        return Ok(model_file.to_path_buf());
    }
    let linked = work_dir.join("model.bin");
    if linked.exists() {
        let _ = fs::remove_file(&linked);
    }
    if fs::hard_link(model_file, &linked).is_ok() {
        return Ok(PathBuf::from("model.bin"));
    }
    Err(format!(
        "模型路径包含中文字符且跨盘符无法硬链接，请将模型文件移入应用 models 目录：{}",
        model_file.display()
    ))
}

async fn run_whisper_cli(
    tracker: &ProgressTracker,
    cancel_flag: &AtomicBool,
    whisper_cli: &Path,
    work_dir: &Path,
    model_file: &Path,
    wav_filename: &str,
    out_prefix_name: &str,
    asr: &AsrConfig,
    item_index: usize,
    title: &str,
) -> Result<Vec<Segment>, String> {
    let model_arg = prepare_ascii_model_arg(work_dir, model_file)?;
    let mut cmd = Command::new(whisper_cli);
    apply_no_window(&mut cmd);
    cmd.current_dir(work_dir);
    cmd.arg("-m")
        .arg(&model_arg)
        .arg("-f")
        .arg(wav_filename)
        .arg("-l")
        .arg(if asr.language.trim().is_empty() {
            "zh"
        } else {
            asr.language.trim()
        })
        .arg("-oj")
        .arg("-of")
        .arg(out_prefix_name)
        .arg("-mc")
        .arg("0")
        .arg("-pp");

    let trimmed_prompt = asr.initial_prompt.trim();
    if !trimmed_prompt.is_empty() && (!cfg!(windows) || trimmed_prompt.is_ascii()) {
        cmd.arg("--prompt").arg(trimmed_prompt);
    }
    if !asr.use_gpu {
        cmd.arg("-ng");
    }

    cmd.stdout(Stdio::null()).stderr(Stdio::piped());

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("启动 whisper-cli 失败：{e}"))?;

    let stderr = child
        .stderr
        .take()
        .ok_or_else(|| "无法读取 whisper-cli 输出".to_string())?;
    let mut reader = BufReader::new(stderr);
    let mut line_buf: Vec<u8> = Vec::new();
    let mut last_err_lines: Vec<String> = Vec::new();
    let mut detected_backend = if asr.use_gpu { "本机引擎" } else { "CPU" }.to_string();

    loop {
        if cancel_flag.load(Ordering::SeqCst) {
            let _ = child.kill().await;
            return Err("已取消语音识别任务".to_string());
        }

        line_buf.clear();
        tokio::select! {
            read_res = reader.read_until(b'\n', &mut line_buf) => {
                match read_res {
                    Ok(0) => break,
                    Ok(_) => {
                        let line = String::from_utf8_lossy(&line_buf)
                            .trim_end_matches(&['\r', '\n'][..])
                            .to_string();
                        if line.contains("using Vulkan")
                            || (line.contains("Vulkan") && line.contains("device"))
                        {
                            detected_backend = "Vulkan GPU".to_string();
                        }
                        if let Some(pct) = parse_whisper_progress_percent(&line) {
                            let overall = 25 + ((pct as f64) * 0.70).round() as u8;
                            tracker.update_recognize(
                                item_index,
                                title,
                                "transcribing",
                                overall.min(95),
                                format!("正在语音识别（{detected_backend} · {pct}%）..."),
                            );
                        } else if !line.trim().is_empty() {
                            last_err_lines.push(line);
                            if last_err_lines.len() > 10 {
                                last_err_lines.remove(0);
                            }
                        }
                    }
                    Err(_) => break,
                }
            }
            _ = tokio::time::sleep(Duration::from_millis(200)) => {
                if cancel_flag.load(Ordering::SeqCst) {
                    let _ = child.kill().await;
                    return Err("已取消语音识别任务".to_string());
                }
            }
        }
    }

    let status = child
        .wait()
        .await
        .map_err(|e| format!("等待 whisper-cli 结束失败：{e}"))?;

    if !status.success() {
        let tail = last_err_lines.join(" | ");
        return Err(format!("whisper-cli 识别失败：{tail}"));
    }

    let json_path = work_dir.join(format!("{out_prefix_name}.json"));
    let parsed = read_whisper_json_lossy(&json_path)?;
    Ok(parse_whisper_json_segments(&parsed))
}

async fn run_cloud_chunks(
    tracker: &ProgressTracker,
    cancel_flag: &AtomicBool,
    chunks: &[PathBuf],
    chunk_seconds: u64,
    asr: &AsrConfig,
    item_index: usize,
    title: &str,
) -> Result<Vec<Segment>, String> {
    if chunks.is_empty() {
        return Err("未能生成有效音频分段".to_string());
    }
    let client = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(20))
        .timeout(Duration::from_secs(300))
        .build()
        .map_err(|e| format!("初始化云端请求客户端失败：{e}"))?;

    let base = asr.cloud_base_url.trim().trim_end_matches('/');
    let endpoint = if base.ends_with("/audio/transcriptions") {
        base.to_string()
    } else {
        format!("{base}/audio/transcriptions")
    };

    let mut all_segments: Vec<Segment> = Vec::new();
    let total_chunks = chunks.len();

    for (idx, chunk_path) in chunks.iter().enumerate() {
        if cancel_flag.load(Ordering::SeqCst) {
            return Err("已取消语音识别任务".to_string());
        }

        let overall = 25 + (((idx as f64) / (total_chunks as f64)) * 70.0).round() as u8;
        tracker.update_recognize(
            item_index,
            title,
            "transcribing",
            overall.min(95),
            format!(
                "正在调用云端 API 识别（第 {} / {} 段 · {}）...",
                idx + 1,
                total_chunks,
                asr.cloud_model
            ),
        );

        let bytes = tokio::fs::read(chunk_path)
            .await
            .map_err(|e| format!("读取音频分段失败：{e}"))?;
        let file_name = chunk_path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("audio.mp3")
            .to_string();
        let file_part = multipart::Part::bytes(bytes)
            .file_name(file_name)
            .mime_str("audio/mpeg")
            .map_err(|e| format!("构建上传分段失败：{e}"))?;

        let mut form = multipart::Form::new()
            .part("file", file_part)
            .text("model", asr.cloud_model.trim().to_string())
            .text("response_format", "verbose_json");

        if !asr.language.trim().is_empty() {
            form = form.text("language", asr.language.trim().to_string());
        }
        if !asr.initial_prompt.trim().is_empty() {
            form = form.text("prompt", asr.initial_prompt.trim().to_string());
        }

        let resp = client
            .post(&endpoint)
            .bearer_auth(asr.cloud_api_key.trim())
            .multipart(form)
            .send()
            .await
            .map_err(|e| format!("云端 API 请求失败：{e}"))?;

        let status = resp.status();
        let text = resp
            .text()
            .await
            .map_err(|e| format!("读取云端 API 响应失败：{e}"))?;

        if !status.is_success() {
            let snippet: String = text.chars().take(280).collect();
            return Err(format!("云端 API 返回错误 ({status})：{snippet}"));
        }

        let body: Value = serde_json::from_str(&text)
            .map_err(|e| format!("云端 API 返回的不是有效 JSON：{e}"))?;
        let offset = (idx as f64) * (chunk_seconds as f64);
        all_segments.extend(parse_cloud_transcription_response(&body, offset));
    }

    Ok(all_segments)
}

enum PreparedMedia {
    LocalWav { wav_filename: String },
    CloudChunks { chunks: Vec<PathBuf>, chunk_seconds: u64 },
}

struct PreparedSession {
    index: usize,
    course: CourseSession,
    label: String,
    work_dir: TempDirGuard,
    media: PreparedMedia,
}

async fn fetch_replay_with_auth_retry(
    app: &AppHandle,
    state: &AppState,
    client: &reqwest::Client,
    base_url: &str,
    cookie_lock: &Arc<RwLock<String>>,
    auth_user_lock: &Arc<RwLock<Option<PlayAuthUser>>>,
    course: &CourseSession,
) -> Result<crate::api::ReplayStreamInfo, String> {
    let cookie = cookie_lock.read().await.clone();
    let cached_user = auth_user_lock.read().await.clone();
    match get_replay_stream(
        client,
        base_url,
        &cookie,
        &course.sub_id,
        course.course_id.as_deref(),
        cached_user.as_ref(),
    )
    .await
    {
        Ok((info, resolved_user)) => {
            if cached_user.is_none() && resolved_user.is_some() {
                *auth_user_lock.write().await = resolved_user.clone();
                *state.play_auth_user.write().await = resolved_user;
            }
            Ok(info)
        }
        Err(ApiError::AuthRequired(_)) => {
            *state.cookie_header.write().await = None;
            *state.play_auth_user.write().await = None;
            *auth_user_lock.write().await = None;
            let new_cookie = open_login_window_and_wait(app, state, false).await?;
            *cookie_lock.write().await = new_cookie.clone();
            let (info, resolved_user) = get_replay_stream(
                client,
                base_url,
                &new_cookie,
                &course.sub_id,
                course.course_id.as_deref(),
                None,
            )
            .await
            .map_err(|e| e.to_string())?;
            if resolved_user.is_some() {
                *auth_user_lock.write().await = resolved_user.clone();
                *state.play_auth_user.write().await = resolved_user;
            }
            Ok(info)
        }
        Err(e) => Err(e.to_string()),
    }
}

/// Extracts complete audio from a remote SCUT replay stream (strictly 1 active call
/// at a time inside the serial Producer) with initial-open retry, duration verification,
/// automatic fresh-signature `-ss` resume, and fast silence pre-check.
async fn prepare_remote_session_audio(
    app: &AppHandle,
    state: &AppState,
    tracker: &ProgressTracker,
    client: &reqwest::Client,
    base_url: &str,
    referer: &str,
    cookie_lock: &Arc<RwLock<String>>,
    auth_user_lock: &Arc<RwLock<Option<PlayAuthUser>>>,
    ffmpeg: &Path,
    asr: &AsrConfig,
    mut course: CourseSession,
    item_index: usize,
    total: usize,
) -> Result<PreparedSession, String> {
    let label = format!("{} ({})", course.course_title, course.course_date);
    tracker.update_fetch(
        item_index,
        &label,
        "replay",
        6,
        format!("正在解析《{}》回放视频流地址...", course.course_title),
    );
    emit_log(
        app,
        "info",
        format!("AI 转写 [{item_index}/{total}]：{label} — 解析回放流..."),
    );

    let mut replay = fetch_replay_with_auth_retry(
        app,
        state,
        client,
        base_url,
        cookie_lock,
        auth_user_lock,
        &course,
    )
    .await?;
    if course.sub_title.is_empty() {
        if let Some(st) = replay.sub_title.clone() {
            course.sub_title = st;
        }
    }

    let temp_root = state.paths.base_dir.join("state");
    let work_dir = TempDirGuard::create_in(&temp_root, ".asr-work")?;

    tracker.update_fetch(
        item_index,
        &label,
        "audio",
        10,
        "正在从百步梯回放流提取轻量音频...",
    );

    if asr.engine == "cloud" {
        let chunk_secs = asr.cloud_chunk_seconds.clamp(120, 1200);
        const MAX_CLOUD_ATTEMPTS: usize = 3;
        let mut last_err = String::new();

        for attempt in 1..=MAX_CLOUD_ATTEMPTS {
            if attempt > 1 {
                tokio::time::sleep(Duration::from_millis(1200)).await;
                for entry in fs::read_dir(work_dir.path()).into_iter().flatten().flatten() {
                    let _ = fs::remove_file(entry.path());
                }
                replay = fetch_replay_with_auth_retry(
                    app,
                    state,
                    client,
                    base_url,
                    cookie_lock,
                    auth_user_lock,
                    &course,
                )
                .await?;
            }

            let cookie_for_req = if replay.needs_credentials {
                Some(cookie_lock.read().await.clone())
            } else {
                None
            };
            let pattern = work_dir.path().join("chunk_%03d.mp3");
            let args = vec![
                "-vn".to_string(),
                "-ac".to_string(),
                "1".to_string(),
                "-ar".to_string(),
                "16000".to_string(),
                "-b:a".to_string(),
                "32k".to_string(),
                "-f".to_string(),
                "segment".to_string(),
                "-segment_time".to_string(),
                chunk_secs.to_string(),
                "-reset_timestamps".to_string(),
                "1".to_string(),
                "-y".to_string(),
                pattern.to_string_lossy().to_string(),
            ];

            let stats = run_ffmpeg_extract_once(
                tracker,
                &state.cancel_flag,
                ffmpeg,
                &replay.url,
                true,
                None,
                0.0,
                None,
                cookie_for_req.as_deref(),
                Some(referer),
                &args,
                item_index,
                &label,
            )
            .await?;

            let incomplete = stats
                .expected_duration_sec
                .map(|exp| exp >= 60.0 && stats.extracted_duration_sec + 18.0 < exp)
                .unwrap_or(false);

            if stats.succeeded && !incomplete {
                let mut chunks: Vec<PathBuf> = fs::read_dir(work_dir.path())
                    .map_err(|e| format!("读取切片目录失败：{e}"))?
                    .flatten()
                    .map(|e| e.path())
                    .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("mp3"))
                    .collect();
                chunks.sort();
                if !chunks.is_empty() {
                    return Ok(PreparedSession {
                        index: item_index,
                        course,
                        label,
                        work_dir,
                        media: PreparedMedia::CloudChunks {
                            chunks,
                            chunk_seconds: chunk_secs,
                        },
                    });
                }
            }

            last_err = if incomplete {
                format!(
                    "音频流提前中断（仅提取 {} / {}）",
                    format_timestamp(Some(stats.extracted_duration_sec)),
                    format_timestamp(stats.expected_duration_sec)
                )
            } else {
                format!("ffmpeg 提取失败：{}", stats.error_tail)
            };
            if attempt < MAX_CLOUD_ATTEMPTS {
                emit_log(
                    app,
                    "warn",
                    format!("{label} {last_err}，正在重新签名重试（{attempt}/{MAX_CLOUD_ATTEMPTS}）..."),
                );
            }
        }
        return Err(format!("云端切片音频未完整下载：{last_err}"));
    }

    // Local WAV extraction with initial-open retry + exact duration check + `-ss` resume
    const MAX_ATTEMPTS: usize = 6;
    let mut parts: Vec<PathBuf> = Vec::new();
    let mut expected_total_secs: Option<f64> = None;
    let mut cumulative_secs = 0.0f64;
    let mut last_err = String::new();
    let mut initial_failures = 0usize;
    let mut resume_failures = 0usize;

    for attempt in 0..MAX_ATTEMPTS {
        if state.cancel_flag.load(Ordering::SeqCst) {
            return Err("已取消语音识别任务".to_string());
        }

        if attempt > 0 {
            // Sleep >1s so SCUT's `rump` proxy always sees a fresh Unix second in `t=`
            tokio::time::sleep(Duration::from_millis(1250)).await;
            if cumulative_secs > 1.0 {
                let done_str = format_timestamp(Some(cumulative_secs));
                let total_str = format_timestamp(expected_total_secs);
                emit_log(
                    app,
                    "warn",
                    format!(
                        "{label} 音频流在 {done_str} 处中断（完整时长 {total_str}），正在重新签名断点续传..."
                    ),
                );
                tracker.update_fetch(
                    item_index,
                    &label,
                    "audio",
                    12,
                    format!("网络波动中断于 {done_str}，正在自动续传..."),
                );
            } else {
                emit_log(
                    app,
                    "warn",
                    format!("{label} 首次打开回放流失败（{last_err}），正在重新签名重试..."),
                );
                tracker.update_fetch(
                    item_index,
                    &label,
                    "audio",
                    10,
                    "正在重新签名并重试拉取音频流...",
                );
            }
            replay = fetch_replay_with_auth_retry(
                app,
                state,
                client,
                base_url,
                cookie_lock,
                auth_user_lock,
                &course,
            )
            .await?;
        }

        let part_path = work_dir.path().join(format!("part_{attempt:02}.wav"));
        let cookie_for_req = if replay.needs_credentials {
            Some(cookie_lock.read().await.clone())
        } else {
            None
        };
        let args = vec![
            "-vn".to_string(),
            "-ac".to_string(),
            "1".to_string(),
            "-ar".to_string(),
            "16000".to_string(),
            "-c:a".to_string(),
            "pcm_s16le".to_string(),
            "-y".to_string(),
            part_path.to_string_lossy().to_string(),
        ];

        let seek_opt = if cumulative_secs > 1.0 {
            Some(cumulative_secs)
        } else {
            None
        };

        let stats = run_ffmpeg_extract_once(
            tracker,
            &state.cancel_flag,
            ffmpeg,
            &replay.url,
            true,
            seek_opt,
            cumulative_secs,
            expected_total_secs,
            cookie_for_req.as_deref(),
            Some(referer),
            &args,
            item_index,
            &label,
        )
        .await?;

        if expected_total_secs.is_none() {
            expected_total_secs = stats.expected_duration_sec;
        }

        let actual_part_secs = wav_pcm16_16k_mono_duration_secs(&part_path)
            .unwrap_or(stats.extracted_duration_sec);

        if actual_part_secs >= 2.0 {
            cumulative_secs += actual_part_secs;
            parts.push(part_path);
            resume_failures = 0;
        } else {
            let _ = fs::remove_file(&part_path);
            if !stats.error_tail.is_empty() {
                last_err = stats.error_tail;
            }
            if cumulative_secs < 1.0 {
                initial_failures += 1;
                if initial_failures >= 3 {
                    return Err(format!("ffmpeg 提取音频失败（已重试 3 次）：{last_err}"));
                }
                continue;
            } else {
                resume_failures += 1;
                if resume_failures >= 2 {
                    break;
                }
                continue;
            }
        }

        if let Some(exp) = expected_total_secs {
            if exp < 60.0 || cumulative_secs + 15.0 >= exp {
                break;
            }
            last_err = format!(
                "已获取 {} / {}",
                format_timestamp(Some(cumulative_secs)),
                format_timestamp(Some(exp))
            );
        } else if stats.succeeded {
            break;
        }
    }

    if parts.is_empty() {
        return Err(format!("未能提取有效音频流：{last_err}"));
    }

    if let Some(exp) = expected_total_secs {
        if exp >= 60.0 && cumulative_secs + 20.0 < exp {
            return Err(format!(
                "网络中断导致音频未完整下载（仅获取 {} / {}），已中止识别以免讲义残缺，请重试",
                format_timestamp(Some(cumulative_secs)),
                format_timestamp(Some(exp))
            ));
        }
    }

    let final_wav = work_dir.path().join("input.wav");
    concat_wav_parts(ffmpeg, work_dir.path(), &parts, &final_wav).await?;

    // Fast 50ms windowed-RMS silence pre-check: skip empty holiday/muted-mic recordings
    // without burning GPU (immune to isolated electrical clicks/pops)
    let wav_for_check = final_wav.clone();
    if let Ok(Some(audio_stats)) =
        tokio::task::spawn_blocking(move || analyze_wav_pcm16_activity(&wav_for_check)).await
    {
        if audio_stats.is_effectively_silent() {
            return Err(audio_stats.silence_reason());
        }
    }

    Ok(PreparedSession {
        index: item_index,
        course,
        label,
        work_dir,
        media: PreparedMedia::LocalWav {
            wav_filename: "input.wav".to_string(),
        },
    })
}

async fn ensure_cookie_for_asr(app: &AppHandle, state: &AppState) -> Result<String, String> {
    if let Some(cookie) = state.cookie_header.read().await.clone() {
        if !cookie.is_empty() {
            return Ok(cookie);
        }
    }
    let status = check_auth_status(app, state, true).await;
    if status.logged_in {
        if let Some(cookie) = state.cookie_header.read().await.clone() {
            return Ok(cookie);
        }
    }
    open_login_window_and_wait(app, state, false).await
}

pub async fn spawn_transcribe_sessions(
    app: AppHandle,
    state: AppState,
    sessions: Vec<CourseSession>,
) -> Result<(), String> {
    if sessions.is_empty() {
        return Err("请至少选择一节课次进行 AI 语音识别".to_string());
    }

    let config_snapshot = state.config.read().await.clone();
    let (ffmpeg, local_engine) = validate_asr_prereqs(&state.paths, &config_snapshot.asr)?;

    if state
        .task_running
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return Err("已有同步或语音识别任务正在运行".to_string());
    }
    state.cancel_flag.store(false, Ordering::SeqCst);

    tauri::async_runtime::spawn(async move {
        let total = sessions.len();
        let tracker = ProgressTracker::new(app.clone(), total);

        let run_result: Result<(), String> = async {
            cleanup_stale_asr_work_dirs(&state.paths.base_dir.join("state"));
            let config = state.config.read().await.clone();
            let base_url = config.base_url.clone();
            let output_dir = state.paths.resolve_output_dir(&config.output_dir);
            let client = build_http_client(&base_url)?;
            let referer = format!("{}/", base_url.trim_end_matches('/'));

            emit_asr_simple(&app, true, "auth", 0, total, "", 2, "正在校验百步梯登录态...");
            let initial_cookie = ensure_cookie_for_asr(&app, &state).await?;
            let cookie_lock = Arc::new(RwLock::new(initial_cookie));
            let initial_play_user = state.play_auth_user.read().await.clone();
            let auth_user_lock = Arc::new(RwLock::new(initial_play_user));
            let manifest_lock = Arc::new(AsyncMutex::new(load_manifest(&state.paths.manifest_file)?));

            let requested_workers = config.asr.asr_concurrency.clamp(1, 4);
            let worker_count = if config.asr.engine == "local" && !config.asr.use_gpu {
                // On CPU-only mode, cap to 2 unless user explicitly wants 1
                requested_workers.min(2).min(total).max(1)
            } else {
                requested_workers.min(total).max(1)
            };

            if total > 1 && worker_count > 1 {
                emit_log(
                    &app,
                    "info",
                    format!(
                        "启动多课并行 AI 转写：单路顺序下载音频 + {worker_count} 路并行识别（共 {total} 节）"
                    ),
                );
            }

            // Strictly 1 serial Producer (max 1 concurrent ffmpeg download) ->
            // 1-slot bounded buffer -> M parallel Recognition Workers.
            let (tx, rx) = mpsc::channel::<PreparedSession>(1);
            let shared_rx = Arc::new(AsyncMutex::new(rx));

            let prod_app = app.clone();
            let prod_state = state.clone();
            let prod_tracker = tracker.clone();
            let prod_client = client.clone();
            let prod_base_url = base_url.clone();
            let prod_referer = referer.clone();
            let prod_cookie = cookie_lock.clone();
            let prod_auth_user = auth_user_lock.clone();
            let prod_ffmpeg = ffmpeg.clone();
            let prod_asr = config.asr.clone();

            let producer_handle = tokio::spawn(async move {
                for (i, course) in sessions.into_iter().enumerate() {
                    if prod_state.cancel_flag.load(Ordering::SeqCst) {
                        break;
                    }
                    let idx = i + 1;
                    let label = format!("{} ({})", course.course_title, course.course_date);
                    match prepare_remote_session_audio(
                        &prod_app,
                        &prod_state,
                        &prod_tracker,
                        &prod_client,
                        &prod_base_url,
                        &prod_referer,
                        &prod_cookie,
                        &prod_auth_user,
                        &prod_ffmpeg,
                        &prod_asr,
                        course,
                        idx,
                        total,
                    )
                    .await
                    {
                        Ok(prepared) => {
                            prod_tracker.set_prefetch_ready(idx, &prepared.label);
                            let send_res = loop {
                                if prod_state.cancel_flag.load(Ordering::SeqCst) {
                                    drop(prepared);
                                    break false;
                                }
                                match tokio::time::timeout(
                                    Duration::from_millis(250),
                                    tx.reserve(),
                                )
                                .await
                                {
                                    Ok(Ok(permit)) => {
                                        permit.send(prepared);
                                        break true;
                                    }
                                    Ok(Err(_)) => {
                                        drop(prepared);
                                        break false;
                                    }
                                    Err(_) => continue,
                                }
                            };
                            if !send_res {
                                break;
                            }
                        }
                        Err(err) => {
                            if prod_state.cancel_flag.load(Ordering::SeqCst) {
                                break;
                            }
                            let detail = format!("{label}：{err}");
                            prod_tracker.record_producer_failure(idx, detail);
                            emit_log(&prod_app, "warn", format!("课次 {label} 跳过：{err}"));
                        }
                    }
                }
                prod_tracker.clear_prefetch();
            });

            let mut worker_handles = Vec::with_capacity(worker_count);
            for _ in 0..worker_count {
                let w_app = app.clone();
                let w_state = state.clone();
                let w_tracker = tracker.clone();
                let w_rx = shared_rx.clone();
                let w_manifest = manifest_lock.clone();
                let w_output_dir = output_dir.clone();
                let w_asr = config.asr.clone();
                let w_local_engine = local_engine.clone();

                worker_handles.push(tokio::spawn(async move {
                    loop {
                        if w_state.cancel_flag.load(Ordering::SeqCst) {
                            break;
                        }
                        let next_item = {
                            let mut guard = w_rx.lock().await;
                            loop {
                                if w_state.cancel_flag.load(Ordering::SeqCst) {
                                    break None;
                                }
                                match tokio::time::timeout(
                                    Duration::from_millis(250),
                                    guard.recv(),
                                )
                                .await
                                {
                                    Ok(item) => break item,
                                    Err(_) => continue,
                                }
                            }
                        };
                        let Some(prepared) = next_item else {
                            break;
                        };
                        if w_state.cancel_flag.load(Ordering::SeqCst) {
                            drop(prepared);
                            break;
                        }

                        let idx = prepared.index;
                        let label = prepared.label.clone();
                        w_tracker.update_recognize(
                            idx,
                            &label,
                            "transcribing",
                            25,
                            if w_asr.engine == "cloud" {
                                "音频已就绪，正在连接云端 API 开始识别..."
                            } else {
                                "音频已就绪，正在加载 Whisper 模型并开始识别..."
                            },
                        );

                        let recog_res: Result<(Vec<Segment>, &'static str), String> = match &prepared.media {
                            PreparedMedia::LocalWav { wav_filename } => {
                                if let Some((whisper_cli, model_file)) = w_local_engine.as_ref() {
                                    run_whisper_cli(
                                        &w_tracker,
                                        &w_state.cancel_flag,
                                        whisper_cli,
                                        prepared.work_dir.path(),
                                        model_file,
                                        wav_filename,
                                        "whisper_out",
                                        &w_asr,
                                        idx,
                                        &label,
                                    )
                                    .await
                                    .map(|segs| (segs, "local_asr"))
                                } else {
                                    Err("本机 whisper.cpp 引擎或模型未就绪".to_string())
                                }
                            }
                            PreparedMedia::CloudChunks {
                                chunks,
                                chunk_seconds,
                            } => run_cloud_chunks(
                                &w_tracker,
                                &w_state.cancel_flag,
                                chunks,
                                *chunk_seconds,
                                &w_asr,
                                idx,
                                &label,
                            )
                            .await
                            .map(|segs| (segs, "cloud_asr")),
                        };

                        match recog_res {
                            Ok((segments, source_tag)) => {
                                if segments.is_empty() {
                                    let reason = format!("{label}：未识别出有效语音内容");
                                    w_tracker.complete_worker(idx, Some(reason));
                                    emit_log(
                                        &w_app,
                                        "warn",
                                        format!("课次 {label} 未识别出有效语音内容。"),
                                    );
                                } else {
                                    w_tracker.update_recognize(
                                        idx,
                                        &label,
                                        "saving",
                                        97,
                                        "正在写入转写讲义并更新清单...",
                                    );
                                    let save_res = {
                                        let mut manifest = w_manifest.lock().await;
                                        let r = export_course_with_source(
                                            &w_output_dir,
                                            &mut manifest,
                                            &prepared.course,
                                            &segments,
                                            true,
                                            Some(source_tag),
                                        )
                                        .and_then(|_| {
                                            save_manifest(&w_state.paths.manifest_file, &manifest)
                                        });
                                        if r.is_ok() {
                                            let mut cached = w_state.cached_courses.write().await;
                                            annotate_sessions_with_manifest(
                                                &mut cached,
                                                &manifest,
                                                &w_output_dir,
                                            );
                                            if !cached.is_empty() {
                                                let _ = w_state.paths.save_courses_cache(&cached);
                                            }
                                        }
                                        r
                                    };

                                    match save_res {
                                        Ok(()) => {
                                            w_tracker.complete_worker(idx, None);
                                            emit_log(
                                                &w_app,
                                                "success",
                                                format!(
                                                    "AI 转写完成：{label}（共 {} 条语句，已受保护）",
                                                    segments.len()
                                                ),
                                            );
                                        }
                                        Err(e) => {
                                            let reason = format!("{label}：写入失败（{e}）");
                                            w_tracker.complete_worker(idx, Some(reason));
                                            emit_log(
                                                &w_app,
                                                "error",
                                                format!("课次 {label} 保存失败：{e}"),
                                            );
                                        }
                                    }
                                }
                            }
                            Err(err) => {
                                if w_state.cancel_flag.load(Ordering::SeqCst) {
                                    drop(prepared);
                                    break;
                                }
                                let reason = format!("{label}：{err}");
                                w_tracker.complete_worker(idx, Some(reason));
                                emit_log(
                                    &w_app,
                                    "error",
                                    format!("课次 {label} AI 转写失败：{err}"),
                                );
                            }
                        }

                        // Immediately reclaim temp WAV directory once this lesson finishes
                        drop(prepared);
                    }
                }));
            }
            drop(shared_rx);

            for handle in worker_handles {
                let _ = handle.await;
            }
            let _ = producer_handle.await;

            if state.cancel_flag.load(Ordering::SeqCst) {
                return Err("已取消 AI 语音识别队列".to_string());
            }
            Ok(())
        }
        .await;

        state.task_running.store(false, Ordering::SeqCst);
        let (success_count, fail_count, failures) = tracker.snapshot_counts();

        match run_result {
            Ok(()) => {
                let (stage, summary) = if success_count == 0 && fail_count > 0 {
                    let detail = failures
                        .last()
                        .cloned()
                        .unwrap_or_else(|| "未知错误".to_string());
                    ("error", format!("AI 语音识别失败：{detail}"))
                } else if fail_count > 0 {
                    (
                        "done",
                        format!(
                            "AI 语音识别队列完成：成功 {success_count} 节，失败/跳过 {fail_count} 节"
                        ),
                    )
                } else {
                    (
                        "done",
                        format!("AI 语音识别全部完成：成功转写并保存 {success_count} 节课程"),
                    )
                };
                emit_asr_terminal(
                    &app,
                    stage,
                    total,
                    success_count,
                    fail_count,
                    failures,
                    if stage == "done" { 100 } else { 0 },
                    summary,
                );
            }
            Err(err) => {
                let cancelled = state.cancel_flag.load(Ordering::SeqCst);
                emit_asr_terminal(
                    &app,
                    if cancelled { "cancelled" } else { "error" },
                    total,
                    success_count,
                    fail_count,
                    failures,
                    0,
                    err.clone(),
                );
                emit_log(&app, if cancelled { "warn" } else { "error" }, err);
            }
        }
    });

    Ok(())
}

pub async fn spawn_transcribe_local_file(
    app: AppHandle,
    state: AppState,
    file_path: String,
    course_title: String,
    course_date: String,
    sub_title: String,
) -> Result<(), String> {
    let source_path = PathBuf::from(&file_path);
    if !source_path.is_file() {
        return Err("所选本地音视频文件不存在".to_string());
    }
    let clean_course = if course_title.trim().is_empty() {
        "本地导入".to_string()
    } else {
        course_title.trim().to_string()
    };

    let config_snapshot = state.config.read().await.clone();
    let (ffmpeg, local_engine) = validate_asr_prereqs(&state.paths, &config_snapshot.asr)?;

    if state
        .task_running
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return Err("已有同步或语音识别任务正在运行".to_string());
    }
    state.cancel_flag.store(false, Ordering::SeqCst);

    tauri::async_runtime::spawn(async move {
        let display = format!("{clean_course} ({course_date})");
        let tracker = ProgressTracker::new(app.clone(), 1);
        let run_result: Result<usize, String> = async {
            let config = state.config.read().await.clone();
            let output_dir = state.paths.resolve_output_dir(&config.output_dir);
            let mut manifest = load_manifest(&state.paths.manifest_file)?;
            let temp_root = state.paths.base_dir.join("state");
            let work_dir = TempDirGuard::create_in(&temp_root, ".asr-work")?;

            tracker.update_fetch(1, &display, "audio", 12, "正在从本地音视频文件提取音频...");

            let (segments, source_tag) = if config.asr.engine == "cloud" {
                let chunk_secs = config.asr.cloud_chunk_seconds.clamp(120, 1200);
                let pattern = work_dir.path().join("chunk_%03d.mp3");
                let args = vec![
                    "-vn".to_string(),
                    "-ac".to_string(),
                    "1".to_string(),
                    "-ar".to_string(),
                    "16000".to_string(),
                    "-b:a".to_string(),
                    "32k".to_string(),
                    "-f".to_string(),
                    "segment".to_string(),
                    "-segment_time".to_string(),
                    chunk_secs.to_string(),
                    "-reset_timestamps".to_string(),
                    "1".to_string(),
                    "-y".to_string(),
                    pattern.to_string_lossy().to_string(),
                ];
                let stats = run_ffmpeg_extract_once(
                    &tracker,
                    &state.cancel_flag,
                    &ffmpeg,
                    &file_path,
                    false,
                    None,
                    0.0,
                    None,
                    None,
                    None,
                    &args,
                    1,
                    &display,
                )
                .await?;
                if !stats.succeeded {
                    return Err(format!("ffmpeg 提取本地音频失败：{}", stats.error_tail));
                }
                let mut chunks: Vec<PathBuf> = fs::read_dir(work_dir.path())
                    .map_err(|e| format!("读取切片目录失败：{e}"))?
                    .flatten()
                    .map(|e| e.path())
                    .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("mp3"))
                    .collect();
                chunks.sort();
                let segs = run_cloud_chunks(
                    &tracker,
                    &state.cancel_flag,
                    &chunks,
                    chunk_secs,
                    &config.asr,
                    1,
                    &display,
                )
                .await?;
                (segs, "cloud_asr")
            } else {
                let (whisper_cli, model_file) = local_engine
                    .as_ref()
                    .ok_or_else(|| "本机 whisper.cpp 引擎或模型未就绪".to_string())?;
                let wav_path = work_dir.path().join("input.wav");
                let args = vec![
                    "-vn".to_string(),
                    "-ac".to_string(),
                    "1".to_string(),
                    "-ar".to_string(),
                    "16000".to_string(),
                    "-c:a".to_string(),
                    "pcm_s16le".to_string(),
                    "-y".to_string(),
                    wav_path.to_string_lossy().to_string(),
                ];
                let stats = run_ffmpeg_extract_once(
                    &tracker,
                    &state.cancel_flag,
                    &ffmpeg,
                    &file_path,
                    false,
                    None,
                    0.0,
                    None,
                    None,
                    None,
                    &args,
                    1,
                    &display,
                )
                .await?;
                if !stats.succeeded {
                    return Err(format!("ffmpeg 提取本地音频失败：{}", stats.error_tail));
                }
                tracker.update_recognize(
                    1,
                    &display,
                    "transcribing",
                    25,
                    "音频提取完成，正在加载 Whisper 模型并开始识别...",
                );
                let segs = run_whisper_cli(
                    &tracker,
                    &state.cancel_flag,
                    whisper_cli,
                    work_dir.path(),
                    model_file,
                    "input.wav",
                    "whisper_out",
                    &config.asr,
                    1,
                    &display,
                )
                .await?;
                (segs, "local_asr")
            };

            if segments.is_empty() {
                return Err("未能从该本地文件中识别出有效语音内容".to_string());
            }

            let file_sig = format!(
                "{file_path}|{}",
                fs::metadata(&source_path).map(|m| m.len()).unwrap_or(0)
            );
            let short_hash = &content_hash(&file_sig)[..8];
            let sub_id = format!("local-{short_hash}");
            let effective_sub_title = if sub_title.trim().is_empty() {
                source_path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("本地音视频")
                    .to_string()
            } else {
                sub_title.trim().to_string()
            };

            let session = CourseSession {
                sub_id,
                course_id: None,
                course_title: clean_course.clone(),
                sub_title: effective_sub_title,
                course_date: course_date.clone(),
                sub_status: "6".to_string(),
                start_sec: None,
                export_status: "ai_exported".to_string(),
                exported_file: None,
                exported_at: None,
                source: Some(source_tag.to_string()),
                ppt_status: "none".to_string(),
                ppt_file: None,
                ppt_page_count: None,
                ppt_exported_at: None,
            };

            tracker.update_recognize(1, &display, "saving", 97, "正在保存本地转写文本...");
            export_course_with_source(
                &output_dir,
                &mut manifest,
                &session,
                &segments,
                true,
                Some(source_tag),
            )?;
            save_manifest(&state.paths.manifest_file, &manifest)?;
            Ok(segments.len())
        }
        .await;

        state.task_running.store(false, Ordering::SeqCst);

        match run_result {
            Ok(count) => {
                let msg = format!("本地文件 AI 转写完成：《{clean_course}》（共 {count} 条语句）");
                emit_log(&app, "success", msg.clone());
                emit_asr_terminal(&app, "done", 1, 1, 0, Vec::new(), 100, msg);
            }
            Err(err) => {
                let cancelled = state.cancel_flag.load(Ordering::SeqCst);
                emit_log(&app, if cancelled { "warn" } else { "error" }, err.clone());
                emit_asr_terminal(
                    &app,
                    if cancelled { "cancelled" } else { "error" },
                    1,
                    0,
                    1,
                    if cancelled { Vec::new() } else { vec![err.clone()] },
                    0,
                    err,
                );
            }
        }
    });

    Ok(())
}

async fn download_with_fallback(
    app: &AppHandle,
    cancel_flag: &AtomicBool,
    asset: &str,
    urls: &[String],
    dest_part: &Path,
) -> Result<(), String> {
    if let Some(parent) = dest_part.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("创建下载目录失败：{e}"))?;
    }
    let client = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(20))
        .timeout(Duration::from_secs(3600))
        .user_agent(BROWSER_UA)
        .build()
        .map_err(|e| format!("初始化下载客户端失败：{e}"))?;

    let mut last_err = String::new();
    for (idx, url) in urls.iter().enumerate() {
        if cancel_flag.load(Ordering::SeqCst) {
            return Err("已取消下载".to_string());
        }
        emit_download_progress(
            app,
            asset,
            true,
            0,
            0,
            "downloading",
            format!("正在连接下载源 ({}/{})...", idx + 1, urls.len()),
        );

        let resp = match client.get(url).send().await {
            Ok(r) if r.status().is_success() => r,
            Ok(r) => {
                last_err = format!("源 {} 返回状态 {}", idx + 1, r.status());
                continue;
            }
            Err(e) => {
                last_err = format!("连接源 {} 失败：{e}", idx + 1);
                continue;
            }
        };

        let total = resp.content_length().unwrap_or(0);
        let mut file = tokio::fs::File::create(dest_part)
            .await
            .map_err(|e| format!("创建临时下载文件失败：{e}"))?;
        let mut stream = resp.bytes_stream();
        let mut downloaded: u64 = 0;
        let mut last_emit = Instant::now() - Duration::from_secs(1);

        let mut stream_ok = true;
        while let Some(chunk_res) = stream.next().await {
            if cancel_flag.load(Ordering::SeqCst) {
                drop(file);
                let _ = fs::remove_file(dest_part);
                return Err("已取消下载".to_string());
            }
            match chunk_res {
                Ok(chunk) => {
                    if let Err(e) = file.write_all(&chunk).await {
                        last_err = format!("写入磁盘失败：{e}");
                        stream_ok = false;
                        break;
                    }
                    downloaded += chunk.len() as u64;
                    if last_emit.elapsed() >= Duration::from_millis(220) {
                        last_emit = Instant::now();
                        let mb_done = (downloaded as f64) / 1024.0 / 1024.0;
                        let msg = if total > 0 {
                            let mb_tot = (total as f64) / 1024.0 / 1024.0;
                            format!("正在下载：{mb_done:.1} MB / {mb_tot:.1} MB")
                        } else {
                            format!("正在下载：{mb_done:.1} MB")
                        };
                        emit_download_progress(
                            app,
                            asset,
                            true,
                            downloaded,
                            total,
                            "downloading",
                            msg,
                        );
                    }
                }
                Err(e) => {
                    last_err = format!("下载流中断：{e}");
                    stream_ok = false;
                    break;
                }
            }
        }

        if stream_ok {
            let _ = file.flush().await;
            return Ok(());
        } else {
            drop(file);
            let _ = fs::remove_file(dest_part);
        }
    }

    Err(format!("所有下载源均失败：{last_err}"))
}

fn extract_zip_matching<F>(zip_path: &Path, dest_dir: &Path, mut matcher: F) -> Result<usize, String>
where
    F: FnMut(&str) -> Option<String>,
{
    fs::create_dir_all(dest_dir).map_err(|e| format!("无法创建目标目录：{e}"))?;
    let file = fs::File::open(zip_path).map_err(|e| format!("打开压缩包失败：{e}"))?;
    let mut archive = zip::ZipArchive::new(file).map_err(|e| format!("解析 ZIP 失败：{e}"))?;
    let mut count = 0usize;

    for i in 0..archive.len() {
        let mut entry = archive
            .by_index(i)
            .map_err(|e| format!("读取压缩包条目失败：{e}"))?;
        if entry.is_dir() {
            continue;
        }
        let name = entry.name().replace('\\', "/");
        if let Some(target_file_name) = matcher(&name) {
            let out_path = dest_dir.join(target_file_name);
            let mut out = fs::File::create(&out_path)
                .map_err(|e| format!("写入解压文件失败：{e}"))?;
            std::io::copy(&mut entry, &mut out)
                .map_err(|e| format!("解压文件内容失败：{e}"))?;
            out.flush().map_err(|e| format!("刷盘失败：{e}"))?;
            count += 1;
        }
    }
    Ok(count)
}

pub fn spawn_download_asset(
    app: AppHandle,
    state: AppState,
    asset: String,
) -> Result<(), String> {
    if state
        .download_running
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return Err("已有组件正在下载中，请等待完成或先取消".to_string());
    }
    state.download_cancel_flag.store(false, Ordering::SeqCst);

    tauri::async_runtime::spawn(async move {
        let res: Result<String, String> = async {
            let paths = &state.paths;
            if asset == "ffmpeg" {
                let tmp = paths.tools_dir.join("ffmpeg.zip.part");
                let urls = vec![
                    "https://www.gyan.dev/ffmpeg/builds/ffmpeg-release-essentials.zip".to_string(),
                    "https://github.com/FFmpeg-Builds/FFmpeg-Builds/releases/download/latest/ffmpeg-master-latest-win64-lgpl.zip".to_string(),
                ];
                download_with_fallback(&app, &state.download_cancel_flag, &asset, &urls, &tmp).await?;
                emit_download_progress(&app, &asset, true, 1, 1, "extracting", "正在解压 ffmpeg.exe...");
                let dest = paths.tools_dir.join("ffmpeg");
                let tmp_clone = tmp.clone();
                let extracted = tokio::task::spawn_blocking(move || {
                    extract_zip_matching(&tmp_clone, &dest, |name| {
                        let base = Path::new(name).file_name()?.to_str()?;
                        if base.eq_ignore_ascii_case("ffmpeg.exe") {
                            Some("ffmpeg.exe".to_string())
                        } else {
                            None
                        }
                    })
                })
                .await
                .map_err(|e| format!("解压任务异常：{e}"))??;
                let _ = fs::remove_file(&tmp);
                if extracted == 0 {
                    return Err("压缩包中未找到 ffmpeg.exe".to_string());
                }
                Ok("ffmpeg 已安装就绪".to_string())
            } else if asset == "whisper_vulkan" || asset == "whisper_cpu" {
                let is_vulkan = asset == "whisper_vulkan";
                let tmp = paths.tools_dir.join("whisper.zip.part");
                let urls = if is_vulkan {
                    vec![
                        "https://github.com/jerryshell/whisper.cpp-windows-vulkan-bin/releases/download/v1.0.0/whisper.cpp-windows-vulkan.zip".to_string(),
                        "https://ghfast.top/https://github.com/jerryshell/whisper.cpp-windows-vulkan-bin/releases/download/v1.0.0/whisper.cpp-windows-vulkan.zip".to_string(),
                    ]
                } else {
                    vec![
                        "https://github.com/ggml-org/whisper.cpp/releases/download/b5907/whisper-bin-x64.zip".to_string(),
                        "https://ghfast.top/https://github.com/ggml-org/whisper.cpp/releases/download/b5907/whisper-bin-x64.zip".to_string(),
                    ]
                };
                download_with_fallback(&app, &state.download_cancel_flag, &asset, &urls, &tmp).await?;
                emit_download_progress(&app, &asset, true, 1, 1, "extracting", "正在解压 whisper-cli 与运行时 DLL...");
                let dest = paths.tools_dir.join("whisper");
                let _ = fs::remove_dir_all(&dest);
                let tmp_clone = tmp.clone();
                let extracted = tokio::task::spawn_blocking(move || {
                    extract_zip_matching(&tmp_clone, &dest, |name| {
                        let base = Path::new(name).file_name()?.to_str()?;
                        let lower = base.to_lowercase();
                        if lower == "whisper-cli.exe" || lower == "main.exe" || lower.ends_with(".dll") {
                            Some(base.to_string())
                        } else {
                            None
                        }
                    })
                })
                .await
                .map_err(|e| format!("解压任务异常：{e}"))??;
                let _ = fs::remove_file(&tmp);
                if extracted == 0 {
                    return Err("压缩包中未找到 whisper-cli.exe".to_string());
                }
                Ok(if is_vulkan {
                    "whisper.cpp (Vulkan GPU 版) 已安装就绪".to_string()
                } else {
                    "whisper.cpp (CPU 通用版) 已安装就绪".to_string()
                })
            } else if let Some(model_id) = asset.strip_prefix("model:") {
                let fname = model_filename_for_id(model_id);
                let dest = paths.models_dir.join(fname);
                let tmp = paths.models_dir.join(format!("{fname}.part"));
                let urls = model_download_urls(model_id);
                download_with_fallback(&app, &state.download_cancel_flag, &asset, &urls, &tmp).await?;
                if dest.exists() {
                    let _ = fs::remove_file(&dest);
                }
                fs::rename(&tmp, &dest).map_err(|e| format!("保存模型文件失败：{e}"))?;
                Ok(format!("语音模型 {fname} 已下载就绪"))
            } else {
                Err(format!("未知下载项：{asset}"))
            }
        }
        .await;

        state.download_running.store(false, Ordering::SeqCst);

        match res {
            Ok(msg) => {
                emit_download_progress(&app, &asset, false, 1, 1, "done", msg);
            }
            Err(err) => {
                let cancelled = state.download_cancel_flag.load(Ordering::SeqCst);
                emit_download_progress(
                    &app,
                    &asset,
                    false,
                    0,
                    0,
                    if cancelled { "cancelled" } else { "error" },
                    err,
                );
            }
        }
    });

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_whisper_json_and_progress_lines() {
        assert_eq!(
            parse_whisper_progress_percent("whisper_print_progress_callback: progress =  42%"),
            Some(42)
        );
        assert_eq!(
            parse_ffmpeg_time_str("out_time=00:12:34.560000"),
            Some("00:12:34".to_string())
        );
        assert_eq!(
            parse_ffmpeg_duration_secs("  Duration: 01:41:07.88, start: 0.000000"),
            Some(6067.88)
        );

        let body = json!({
            "transcription": [
                { "offsets": { "from": 1500, "to": 4200 }, "text": " 大家好，今天讲傅里叶变换。 " },
                { "offsets": { "from": 4200, "to": 8000 }, "text": "   " },
                { "offsets": { "from": 8000, "to": 12500 }, "text": "重点看 FFT 蝶形运算。" }
            ]
        });
        let segs = parse_whisper_json_segments(&body);
        assert_eq!(segs.len(), 2);
        assert_eq!(segs[0].start, Some(1.5));
        assert_eq!(segs[0].text, "大家好，今天讲傅里叶变换。");
        assert_eq!(segs[1].start, Some(8.0));
        assert_eq!(segs[1].text, "重点看 FFT 蝶形运算。");

        let noisy = vec![
            Segment { start: Some(0.0), end: Some(30.0), text: "字幕志愿者 杨栋梁".to_string() },
            Segment { start: Some(30.0), end: Some(60.0), text: "杨栋梁 杨栋梁 杨栋梁".to_string() },
            Segment { start: Some(60.0), end: Some(90.0), text: "幻觉循环".to_string() },
            Segment { start: Some(90.0), end: Some(120.0), text: "幻觉循环".to_string() },
            Segment { start: Some(120.0), end: Some(150.0), text: "幻觉循环".to_string() },
            Segment { start: Some(150.0), end: Some(155.0), text: "今天讲解拉格朗日方程。".to_string() },
        ];
        let cleaned = filter_asr_hallucinations(noisy);
        assert_eq!(cleaned.len(), 1);
        assert_eq!(cleaned[0].text, "今天讲解拉格朗日方程。");
    }

    #[test]
    fn parses_cloud_verbose_json_and_plain_text_with_chunk_offset() {
        let verbose = json!({
            "segments": [
                { "start": 2.5, "end": 6.0, "text": "第一段" },
                { "start": 6.0, "end": 10.0, "text": "第二段" }
            ]
        });
        let segs = parse_cloud_transcription_response(&verbose, 600.0);
        assert_eq!(segs.len(), 2);
        assert_eq!(segs[0].start, Some(602.5));
        assert_eq!(segs[1].end, Some(610.0));

        let plain = json!({
            "text": "欢迎来到机器学习课堂今天我们讲解支持向量机的核函数。接下来看看对偶问题如何推导。"
        });
        let plain_segs = parse_cloud_transcription_response(&plain, 1200.0);
        assert_eq!(plain_segs.len(), 2);
        assert_eq!(plain_segs[0].start, Some(1200.0));
        assert!(plain_segs[0].text.contains("支持向量机"));
    }

    #[test]
    fn resolves_ascii_relative_model_path_under_chinese_base_dir() {
        let work = PathBuf::from(r"D:\文档\项目\旷课神器\state\.asr-work-123-0");
        let model = PathBuf::from(r"D:\文档\项目\旷课神器\models\ggml-belle-large-v3-zh-punct-q8_0.bin");
        let rel = make_relative_path(&work, &model).expect("relative path");
        assert!(rel.to_string_lossy().is_ascii());
        assert_eq!(
            rel.to_string_lossy().replace('\\', "/"),
            "../../models/ggml-belle-large-v3-zh-punct-q8_0.bin"
        );
    }

    #[test]
    fn coordinates_multi_worker_parallel_progress_and_single_prefetch() {
        let mut st = MultiWorkerProgressState::new(4);
        st.update_fetch(1, "课1", "audio", 15, "提取 1".to_string());
        let p0 = st.to_payload(true);
        assert_eq!(p0.stage, "audio");
        assert!(p0.active_workers.is_empty());

        // Workers 1 & 2 recognizing simultaneously while producer prefetches lesson 3
        st.update_worker(1, "课1", "transcribing", 60, "Vulkan 50%".to_string());
        st.update_worker(2, "课2", "transcribing", 30, "Vulkan 10%".to_string());
        st.update_fetch(3, "课3", "audio", 14, "提取 00:20:00".to_string());

        let p1 = st.to_payload(true);
        assert_eq!(p1.active_workers.len(), 2);
        assert_eq!(p1.prefetch_title.as_deref(), Some("3/4 课3"));
        assert_eq!(p1.prefetch_message.as_deref(), Some("提取 00:20:00"));
        assert_eq!(p1.percent, 23); // (0 + 60 + 30) / 4 = 22.5 -> 23%

        st.complete_worker(1, None);
        st.record_producer_failure(4, "课4：全程静音".to_string());
        let p2 = st.to_payload(true);
        assert_eq!(p2.completed_count, 1);
        assert_eq!(p2.failed_count, 1);
        assert_eq!(p2.failures.len(), 1);
    }

    #[test]
    fn reads_wav_duration_and_detects_silence_peak_db() {
        let dir = tempfile::tempdir().unwrap();
        let silent_wav = dir.path().join("silent.wav");
        let clicky_silent_wav = dir.path().join("clicky_silent.wav");
        let loud_wav = dir.path().join("loud.wav");

        let write_pcm16_wav = |path: &Path, samples: &[i16]| {
            let data_bytes = (samples.len() * 2) as u32;
            let mut bytes = Vec::with_capacity(samples.len() * 2 + 44);
            bytes.extend_from_slice(b"RIFF");
            bytes.extend_from_slice(&0u32.to_le_bytes());
            bytes.extend_from_slice(b"WAVE");
            bytes.extend_from_slice(b"LIST");
            bytes.extend_from_slice(&4u32.to_le_bytes());
            bytes.extend_from_slice(b"INFO");
            bytes.extend_from_slice(b"data");
            bytes.extend_from_slice(&data_bytes.to_le_bytes());
            for &s in samples {
                bytes.extend_from_slice(&s.to_le_bytes());
            }
            fs::write(path, &bytes).unwrap();
        };

        write_pcm16_wav(&silent_wav, &vec![5i16; 32_000]); // 2s ~ -76 dB
        write_pcm16_wav(&loud_wav, &vec![16_384i16; 32_000]); // 2s ~ -6 dB

        // 70s empty classroom (-76 dB noise floor) with 2 loud 1-second clicks (0 dB peak)
        let mut clicky = vec![5i16; 70 * 16_000];
        for i in 0..16_000 {
            clicky[10 * 16_000 + i] = 20_000;
            clicky[50 * 16_000 + i] = 20_000;
        }
        write_pcm16_wav(&clicky_silent_wav, &clicky);

        let dur = wav_pcm16_16k_mono_duration_secs(&silent_wav).unwrap();
        assert!((dur - 2.0).abs() < 0.001);
        assert!(wav_pcm16_peak_db(&silent_wav).unwrap() < -60.0);
        assert!(wav_pcm16_peak_db(&loud_wav).unwrap() > -7.0);

        let silent_stats = analyze_wav_pcm16_activity(&silent_wav).unwrap();
        assert!(silent_stats.is_effectively_silent());

        let clicky_stats = analyze_wav_pcm16_activity(&clicky_silent_wav).unwrap();
        assert!(clicky_stats.peak_db > -6.0); // isolated clicks tricked naive peak!
        assert!(clicky_stats.p95_rms_db < -60.0); // P95 RMS stays at noise floor
        assert_eq!(clicky_stats.active_secs, 2);
        assert!(clicky_stats.is_effectively_silent());

        let loud_stats = analyze_wav_pcm16_activity(&loud_wav).unwrap();
        assert!(!loud_stats.is_effectively_silent());
    }

    #[test]
    fn parses_whisper_json_with_truncated_utf8_bytes_and_control_chars() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("broken_utf8.json");
        let mut bytes: Vec<u8> = Vec::new();
        bytes.extend_from_slice(br#"{"transcription":[{"offsets":{"from":0,"to":3000},"text":""#);
        bytes.extend_from_slice("图像滤波".as_bytes());
        bytes.extend_from_slice(&[0xE4, 0xB8]); // truncated 3-byte UTF-8 Chinese char
        bytes.push(0x07); // stray raw control byte
        bytes.extend_from_slice("原理。".as_bytes());
        bytes.extend_from_slice(br#""}]}"#);
        fs::write(&path, &bytes).unwrap();

        let parsed = read_whisper_json_lossy(&path).expect("should parse lossy JSON");
        let segs = parse_whisper_json_segments(&parsed);
        assert_eq!(segs.len(), 1);
        assert_eq!(segs[0].text, "图像滤波原理。");
        assert!(!segs[0].text.contains('\u{FFFD}'));
    }
}
