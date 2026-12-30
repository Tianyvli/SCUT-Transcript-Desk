use crate::models::{
    CourseSession, EmptyCheckRecord, Manifest, ManifestItem, TranscriptDocument, TranscriptLine,
};
use regex::Regex;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::OnceLock;

const TEXT_KEYS: [&str; 7] = [
    "Text",
    "text",
    "zhtext",
    "statement",
    "content",
    "sentence",
    "value",
];

static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, PartialEq)]
pub struct Segment {
    pub start: Option<f64>,
    pub end: Option<f64>,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExportOutcome {
    Empty,
    Unchanged(PathBuf),
    Written(PathBuf),
}

fn br_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)<br\s*/?>").unwrap())
}

fn tag_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"<[^>]*>").unwrap())
}

fn ws_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\s+").unwrap())
}

fn illegal_file_chars_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r#"[<>:"/\\|?*\x00-\x1f]"#).unwrap())
}

fn reserved_name_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)^(con|prn|aux|nul|com[1-9]|lpt[1-9])(?:\.|$)").unwrap())
}

fn numeric_str_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^\d+(?:\.\d+)?$").unwrap())
}

fn timestamp_line_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^\[(\d{2}):(\d{2}):(\d{2})\]\s*(.*)$").unwrap())
}

pub fn strip_html(value: &str) -> String {
    let s = br_regex().replace_all(value, "\n");
    let s = tag_regex().replace_all(&s, " ");
    let s = s
        .replace("&nbsp;", " ")
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">");
    ws_regex().replace_all(&s, " ").trim().to_string()
}

pub fn format_timestamp(seconds: Option<f64>) -> String {
    let raw = seconds.unwrap_or(0.0);
    let value = if raw.is_finite() && raw > 0.0 {
        raw.floor() as u64
    } else {
        0
    };
    let hours = value / 3600;
    let minutes = (value % 3600) / 60;
    let secs = value % 60;
    format!("{hours:02}:{minutes:02}:{secs:02}")
}

fn numeric(value: Option<&Value>) -> Option<f64> {
    let v = value?;
    if let Some(n) = v.as_f64() {
        if n.is_finite() {
            return Some(if n > 100_000_000_000.0 { n / 1000.0 } else { n });
        }
    }
    if let Some(s) = v.as_str() {
        let trimmed = s.trim();
        if numeric_str_regex().is_match(trimmed) {
            if let Ok(n) = trimmed.parse::<f64>() {
                if n.is_finite() {
                    return Some(if n > 100_000_000_000.0 { n / 1000.0 } else { n });
                }
            }
        }
    }
    None
}

fn absolute_time(value: Option<&Value>, course_start_sec: Option<f64>) -> Option<f64> {
    if let Some(n) = numeric(value) {
        if n > 1_000_000_000.0 {
            if let Some(start) = course_start_sec {
                if start != 0.0 {
                    return Some(n - start);
                }
            }
        }
        return Some(n);
    }
    if let Some(s) = value.and_then(|v| v.as_str()) {
        let trimmed = s.trim();
        if let Some(start) = course_start_sec {
            if start != 0.0 {
                if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(trimmed) {
                    return Some((dt.timestamp_millis() as f64) / 1000.0 - start);
                }
                if let Ok(naive) = chrono::NaiveDateTime::parse_from_str(trimmed, "%Y-%m-%d %H:%M:%S")
                {
                    let tz = chrono::FixedOffset::east_opt(8 * 3600)?;
                    if let Some(dt) = naive.and_local_timezone(tz).single() {
                        return Some((dt.timestamp_millis() as f64) / 1000.0 - start);
                    }
                }
            }
        }
    }
    None
}

fn text_from(item: &Value) -> String {
    for key in TEXT_KEYS {
        if let Some(v) = item.get(key) {
            let raw = match v {
                Value::String(s) => s.clone(),
                Value::Number(n) => n.to_string(),
                _ => continue,
            };
            let cleaned = strip_html(&raw);
            if !cleaned.is_empty() {
                return cleaned;
            }
        }
    }
    String::new()
}

fn content_items(payload: &Value) -> (Option<&Value>, Option<&Vec<Value>>) {
    let root = payload
        .get("data")
        .or_else(|| payload.get("result"))
        .unwrap_or(payload);
    let list = root
        .get("list")
        .or_else(|| root.get("data"))
        .unwrap_or(root);
    let first = if let Some(arr) = list.as_array() {
        arr.first()
    } else {
        Some(list)
    };
    let items = first.and_then(|f| {
        f.get("all_content")
            .or_else(|| f.get("content"))
            .and_then(|v| v.as_array())
    });
    (first, items)
}

pub fn normalize_transcription(payload: &Value, course_start_sec: Option<f64>) -> Vec<Segment> {
    let (Some(first), Some(items)) = content_items(payload) else {
        return Vec::new();
    };
    let is_ai = first.get("trans_type").and_then(|v| v.as_str()) == Some("ai")
        || items.iter().any(|item| item.get("time").is_some());

    let mut segments = Vec::with_capacity(items.len());
    for (index, item) in items.iter().enumerate() {
        let next = items.get(index + 1);
        let start = if is_ai {
            absolute_time(
                item.get("time")
                    .or_else(|| item.get("start"))
                    .or_else(|| item.get("BeginSec")),
                course_start_sec,
            )
        } else {
            absolute_time(
                item.get("BeginSec")
                    .or_else(|| item.get("begin_sec"))
                    .or_else(|| item.get("start")),
                course_start_sec,
            )
        };
        let fallback = if index == 0 { Some(0.0) } else { None };
        let text = text_from(item);
        if text.is_empty() {
            continue;
        }
        let next_start = next.and_then(|n| {
            if is_ai {
                absolute_time(
                    n.get("time")
                        .or_else(|| n.get("start"))
                        .or_else(|| n.get("BeginSec")),
                    course_start_sec,
                )
            } else {
                absolute_time(
                    n.get("BeginSec")
                        .or_else(|| n.get("begin_sec"))
                        .or_else(|| n.get("start")),
                    course_start_sec,
                )
            }
        });
        let own_end = if is_ai {
            absolute_time(
                item.get("end")
                    .or_else(|| item.get("EndSec"))
                    .or_else(|| item.get("end_time")),
                course_start_sec,
            )
        } else {
            absolute_time(
                item.get("EndSec")
                    .or_else(|| item.get("end_sec"))
                    .or_else(|| item.get("end")),
                course_start_sec,
            )
        };
        segments.push(Segment {
            start: start.or(fallback),
            end: next_start.or(own_end),
            text,
        });
    }

    let mut deduped: Vec<Segment> = Vec::with_capacity(segments.len());
    for segment in segments {
        if let Some(prev) = deduped.last() {
            if prev.text == segment.text && prev.start == segment.start {
                continue;
            }
        }
        deduped.push(segment);
    }

    deduped.sort_by(|a, b| {
        let sa = a.start.unwrap_or(0.0);
        let sb = b.start.unwrap_or(0.0);
        sa.partial_cmp(&sb).unwrap_or(std::cmp::Ordering::Equal)
    });
    deduped
}

pub fn render_transcript(course: &CourseSession, segments: &[Segment]) -> String {
    let title = if course.course_title.is_empty() {
        "未命名课程"
    } else {
        &course.course_title
    };
    let mut header_lines: Vec<String> = Vec::with_capacity(5);
    header_lines.push(format!("课程：{title}"));
    if !course.sub_title.is_empty() {
        header_lines.push(format!("课次：{}", course.sub_title));
    }
    header_lines.push(format!("日期：{}", course.course_date));
    header_lines.push(format!("课次 ID：{}", course.sub_id));
    header_lines.push(String::new());
    let header = header_lines.join("\n");

    let body = segments
        .iter()
        .map(|s| format!("[{}] {}", format_timestamp(s.start), s.text))
        .collect::<Vec<_>>()
        .join("\n");

    format!("{header}{body}\n")
}

pub fn safe_file_part(value: &str) -> String {
    let source = if value.is_empty() { "未命名" } else { value };
    let replaced = illegal_file_chars_regex().replace_all(source, "_");
    let collapsed = ws_regex().replace_all(&replaced, " ");
    let trimmed = collapsed.trim();
    let truncated: String = trimmed.chars().take(100).collect();
    let cleaned = truncated.trim_end_matches(['.', ' ']);
    let part = if cleaned.is_empty() { "未命名" } else { cleaned };
    if reserved_name_regex().is_match(part) {
        format!("_{part}")
    } else {
        part.to_string()
    }
}

pub fn output_file_name(course: &CourseSession) -> String {
    format!(
        "{}_{}_sub-{}.txt",
        safe_file_part(&course.course_date),
        safe_file_part(&course.course_title),
        safe_file_part(&course.sub_id)
    )
}

pub fn output_relative_path(course: &CourseSession) -> String {
    format!(
        "{}/{}",
        safe_file_part(&course.course_title),
        output_file_name(course)
    )
}

pub fn content_hash(content: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(content.as_bytes());
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(digest.len() * 2);
    for byte in digest {
        use std::fmt::Write;
        let _ = write!(&mut hex, "{byte:02x}");
    }
    hex
}

pub fn load_manifest(file: &Path) -> Result<Manifest, String> {
    match fs::read_to_string(file) {
        Ok(raw) => {
            let stripped = raw.trim_start_matches('\u{feff}');
            serde_json::from_str::<Manifest>(stripped)
                .map_err(|e| format!("解析导出清单失败：{e}"))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Manifest::default()),
        Err(e) => Err(format!("读取导出清单失败：{e}")),
    }
}

pub fn write_atomic_with_bom(file: &Path, content: &str) -> Result<(), String> {
    if let Some(parent) = file.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("无法创建目录：{e}"))?;
    }
    let seq = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let file_name = file
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("file");
    let temporary = file.with_file_name(format!("{file_name}.{pid}.{seq}.tmp"));
    let mut bytes = Vec::with_capacity(3 + content.len());
    bytes.extend_from_slice(&[0xEF, 0xBB, 0xBF]);
    bytes.extend_from_slice(content.as_bytes());
    fs::write(&temporary, bytes).map_err(|e| format!("写入临时文件失败：{e}"))?;
    if let Err(e) = fs::rename(&temporary, file) {
        let _ = fs::remove_file(&temporary);
        return Err(format!("替换目标文件失败：{e}"));
    }
    Ok(())
}

pub fn save_manifest(file: &Path, manifest: &Manifest) -> Result<(), String> {
    let body = serde_json::to_string_pretty(manifest)
        .map_err(|e| format!("序列化导出清单失败：{e}"))?;
    write_atomic_with_bom(file, &format!("{body}\n"))
}

pub fn export_course(
    output_dir: &Path,
    manifest: &mut Manifest,
    course: &CourseSession,
    segments: &[Segment],
    force_overwrite: bool,
) -> Result<ExportOutcome, String> {
    export_course_with_source(output_dir, manifest, course, segments, force_overwrite, None)
}

pub fn export_course_with_source(
    output_dir: &Path,
    manifest: &mut Manifest,
    course: &CourseSession,
    segments: &[Segment],
    force_overwrite: bool,
    source: Option<&str>,
) -> Result<ExportOutcome, String> {
    let now = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let is_platform_write = matches!(source, None | Some("platform"));

    // Protect existing AI-generated transcripts during routine incremental platform sync
    if is_platform_write && !force_overwrite {
        if let Some(old) = manifest.items.get(&course.sub_id) {
            if matches!(old.source.as_deref(), Some("local_asr") | Some("cloud_asr")) {
                let existing = output_dir.join(&old.file);
                if existing.is_file() {
                    manifest.empty_checked.remove(&course.sub_id);
                    return Ok(ExportOutcome::Unchanged(existing));
                }
            }
        }
    }

    if segments.is_empty() {
        if !manifest.items.contains_key(&course.sub_id) {
            manifest.empty_checked.insert(
                course.sub_id.clone(),
                EmptyCheckRecord {
                    course_title: course.course_title.clone(),
                    course_date: course.course_date.clone(),
                    checked_at: now,
                },
            );
        }
        return Ok(ExportOutcome::Empty);
    }
    let content = render_transcript(course, segments);
    let hash = content_hash(&content);
    let filename = output_relative_path(course);
    let file = output_dir.join(&filename);

    if !force_overwrite {
        if let Some(old) = manifest.items.get(&course.sub_id) {
            if old.hash == hash && old.file == filename && file.is_file() {
                manifest.empty_checked.remove(&course.sub_id);
                return Ok(ExportOutcome::Unchanged(file));
            }
        }
    }

    write_atomic_with_bom(&file, &content)?;
    manifest.empty_checked.remove(&course.sub_id);
    manifest.items.insert(
        course.sub_id.clone(),
        ManifestItem {
            hash,
            file: filename,
            course_title: course.course_title.clone(),
            course_date: course.course_date.clone(),
            updated_at: now,
            source: source.map(|s| s.to_string()),
        },
    );
    Ok(ExportOutcome::Written(file))
}

pub fn parse_transcript_document(
    relative_path: String,
    full_path: PathBuf,
    raw_with_bom: &str,
) -> TranscriptDocument {
    let raw = raw_with_bom.trim_start_matches('\u{feff}').replace("\r\n", "\n");
    let mut course_title = String::new();
    let mut sub_title = String::new();
    let mut course_date = String::new();
    let mut sub_id = String::new();
    let mut lines = Vec::new();

    for line in raw.lines() {
        if let Some(rest) = line.strip_prefix("课程：") {
            if course_title.is_empty() {
                course_title = rest.trim().to_string();
                continue;
            }
        }
        if let Some(rest) = line.strip_prefix("课次：") {
            if sub_title.is_empty() {
                sub_title = rest.trim().to_string();
                continue;
            }
        }
        if let Some(rest) = line.strip_prefix("日期：") {
            if course_date.is_empty() {
                course_date = rest.trim().to_string();
                continue;
            }
        }
        if let Some(rest) = line.strip_prefix("课次 ID：") {
            if sub_id.is_empty() {
                sub_id = rest.trim().to_string();
                continue;
            }
        }
        if let Some(caps) = timestamp_line_regex().captures(line) {
            let h: u64 = caps[1].parse().unwrap_or(0);
            let m: u64 = caps[2].parse().unwrap_or(0);
            let s: u64 = caps[3].parse().unwrap_or(0);
            let text = caps[4].trim().to_string();
            if !text.is_empty() {
                lines.push(TranscriptLine {
                    timestamp: format!("{h:02}:{m:02}:{s:02}"),
                    seconds: h * 3600 + m * 60 + s,
                    text,
                });
            }
        } else if !line.trim().is_empty() {
            lines.push(TranscriptLine {
                timestamp: String::new(),
                seconds: 0,
                text: line.trim().to_string(),
            });
        }
    }

    TranscriptDocument {
        relative_path,
        full_path: full_path.to_string_lossy().to_string(),
        course_title,
        sub_title,
        course_date,
        sub_id,
        raw_content: raw,
        lines,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn sample_course(sub_id: &str, title: &str, date: &str) -> CourseSession {
        CourseSession {
            sub_id: sub_id.to_string(),
            course_id: None,
            course_title: title.to_string(),
            sub_title: String::new(),
            course_date: date.to_string(),
            sub_status: "6".to_string(),
            start_sec: None,
            export_status: "pending".to_string(),
            exported_file: None,
            exported_at: None,
            source: None,
            ppt_status: "none".to_string(),
            ppt_file: None,
            ppt_page_count: None,
            ppt_exported_at: None,
        }
    }

    #[test]
    fn formats_timestamps_as_hh_mm_ss() {
        assert_eq!(format_timestamp(Some(0.0)), "00:00:00");
        assert_eq!(format_timestamp(Some(3661.9)), "01:01:01");
        assert_eq!(format_timestamp(Some(-5.0)), "00:00:00");
    }

    #[test]
    fn normalizes_traditional_transcription_records() {
        let payload = json!({
            "data": {
                "list": [{
                    "trans_type": "manual",
                    "all_content": [
                        { "BeginSec": 2, "EndSec": 5, "Text": "<b>第一句</b>" },
                        { "BeginSec": 5, "EndSec": 8, "Text": "第二句", "TransText": "Second sentence" }
                    ]
                }]
            }
        });
        assert_eq!(
            normalize_transcription(&payload, None),
            vec![
                Segment { start: Some(2.0), end: Some(5.0), text: "第一句".to_string() },
                Segment { start: Some(5.0), end: Some(8.0), text: "第二句".to_string() }
            ]
        );
    }

    #[test]
    fn normalizes_ai_records_with_absolute_time_values() {
        let payload = json!({
            "data": {
                "list": [{
                    "trans_type": "ai",
                    "all_content": [
                        { "time": "2026-09-07T10:00:05+08:00", "content": "  第一段  " },
                        { "time": "2026-09-07T10:00:09+08:00", "content": "第二段" }
                    ]
                }]
            }
        });
        let start_sec = chrono::DateTime::parse_from_rfc3339("2026-09-07T10:00:00+08:00")
            .unwrap()
            .timestamp() as f64;
        assert_eq!(
            normalize_transcription(&payload, Some(start_sec)),
            vec![
                Segment { start: Some(5.0), end: Some(9.0), text: "第一段".to_string() },
                Segment { start: Some(9.0), end: None, text: "第二段".to_string() }
            ]
        );
    }

    #[test]
    fn ignores_empty_records_and_sanitizes_filenames() {
        let payload = json!({ "data": { "list": [{ "all_content": [{ "BeginSec": 0, "Text": "  " }] }] } });
        assert!(normalize_transcription(&payload, None).is_empty());
        assert_eq!(safe_file_part(r#"a<>:"/\|?*b"#), "a_________b");
        assert_eq!(safe_file_part(".."), "未命名");
        assert_eq!(safe_file_part("CON"), "_CON");
        assert_eq!(safe_file_part("课程. "), "课程");
    }

    #[test]
    fn writes_bom_manifest_and_skips_unchanged_exports() {
        let temp = tempfile::tempdir().unwrap();
        let manifest_file = temp.path().join("state").join("manifest.json");
        let output_dir = temp.path().join("exports");

        let mut manifest = load_manifest(&manifest_file).unwrap();
        let course = sample_course("42", "测试课", "2026-09-07");
        let segments = vec![Segment { start: Some(1.0), end: None, text: "内容".to_string() }];

        let first = export_course(&output_dir, &mut manifest, &course, &segments, false).unwrap();
        let first_path = match first {
            ExportOutcome::Written(p) => p,
            other => panic!("expected written, got {other:?}"),
        };
        assert_eq!(manifest.items["42"].file, "测试课/2026-09-07_测试课_sub-42.txt");

        save_manifest(&manifest_file, &manifest).unwrap();
        let raw_bytes = fs::read(&manifest_file).unwrap();
        assert_eq!(&raw_bytes[0..3], &[0xEF, 0xBB, 0xBF]);

        let mut loaded = load_manifest(&manifest_file).unwrap();
        let second = export_course(&output_dir, &mut loaded, &course, &segments, false).unwrap();
        assert!(matches!(second, ExportOutcome::Unchanged(_)));

        fs::remove_file(&first_path).unwrap();
        let restored = export_course(&output_dir, &mut loaded, &course, &segments, false).unwrap();
        assert!(matches!(restored, ExportOutcome::Written(_)));
        assert!(first_path.is_file());

        let updated = export_course(
            &output_dir,
            &mut loaded,
            &course,
            &[Segment { start: Some(1.0), end: None, text: "新内容".to_string() }],
            false,
        )
        .unwrap();
        assert!(matches!(updated, ExportOutcome::Written(_)));
        let content = fs::read_to_string(&first_path).unwrap();
        assert!(content.contains("新内容"));
    }

    #[test]
    fn tracks_empty_checked_and_clears_when_transcript_arrives() {
        let temp = tempfile::tempdir().unwrap();
        let manifest_file = temp.path().join("state").join("manifest.json");
        let output_dir = temp.path().join("exports");

        let mut manifest = load_manifest(&manifest_file).unwrap();
        let course = sample_course("99", "工程制图", "2026-10-29");

        let empty_res = export_course(&output_dir, &mut manifest, &course, &[], false).unwrap();
        assert!(matches!(empty_res, ExportOutcome::Empty));
        assert!(manifest.empty_checked.contains_key("99"));
        assert!(!manifest.items.contains_key("99"));

        save_manifest(&manifest_file, &manifest).unwrap();
        let mut reloaded = load_manifest(&manifest_file).unwrap();
        assert!(reloaded.empty_checked.contains_key("99"));

        let written_res = export_course(
            &output_dir,
            &mut reloaded,
            &course,
            &[Segment { start: Some(3.0), end: None, text: "已生成转写".to_string() }],
            false,
        )
        .unwrap();
        assert!(matches!(written_res, ExportOutcome::Written(_)));
        assert!(!reloaded.empty_checked.contains_key("99"));
        assert!(reloaded.items.contains_key("99"));
    }

    #[test]
    fn protects_ai_transcript_from_routine_platform_overwrite() {
        let temp = tempfile::tempdir().unwrap();
        let output_dir = temp.path().join("exports");
        let mut manifest = Manifest::default();
        let course = sample_course("77", "机器学习", "2026-11-10");

        let ai_res = export_course_with_source(
            &output_dir,
            &mut manifest,
            &course,
            &[Segment { start: Some(5.0), end: None, text: "Whisper 精准转写".to_string() }],
            true,
            Some("local_asr"),
        )
        .unwrap();
        let ai_path = match ai_res {
            ExportOutcome::Written(p) => p,
            other => panic!("expected written, got {other:?}"),
        };
        assert_eq!(manifest.items["77"].source.as_deref(), Some("local_asr"));

        // Routine platform sync (empty or different text, force_overwrite=false) must preserve AI transcript
        let routine_empty = export_course(&output_dir, &mut manifest, &course, &[], false).unwrap();
        assert!(matches!(routine_empty, ExportOutcome::Unchanged(_)));
        let routine_new = export_course(
            &output_dir,
            &mut manifest,
            &course,
            &[Segment { start: Some(5.0), end: None, text: "平台低质字幕".to_string() }],
            false,
        )
        .unwrap();
        assert!(matches!(routine_new, ExportOutcome::Unchanged(_)));
        assert!(fs::read_to_string(&ai_path).unwrap().contains("Whisper 精准转写"));

        // Explicit manual force_overwrite replaces it cleanly
        let forced = export_course(
            &output_dir,
            &mut manifest,
            &course,
            &[Segment { start: Some(5.0), end: None, text: "平台正式字幕".to_string() }],
            true,
        )
        .unwrap();
        assert!(matches!(forced, ExportOutcome::Written(_)));
        assert!(fs::read_to_string(&ai_path).unwrap().contains("平台正式字幕"));
        assert_eq!(manifest.items["77"].source, None);
    }

    #[test]
    fn matches_legacy_sha256_format_without_bom() {
        let mut course = sample_course("42", "测试课", "2026-09-07");
        course.sub_title = "第1-2节".to_string();
        let content = render_transcript(
            &course,
            &[Segment { start: Some(17.0), end: None, text: "你好".to_string() }],
        );
        assert_eq!(
            content,
            "课程：测试课\n课次：第1-2节\n日期：2026-09-07\n课次 ID：42\n[00:00:17] 你好\n"
        );
    }
}
