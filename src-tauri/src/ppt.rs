use crate::api::{
    append_client_uuid, build_http_client, extract_bearer_token_from_cookie, get_play_auth_user,
    get_replay_stream_for_video_ppt, get_session_ppt_list, next_play_auth_timestamp,
    sign_play_auth_url, ApiError, PlayAuthUser, PptSlideItem, BROWSER_UA,
};
use crate::auth::{check_auth_status, open_login_window_and_wait};
use crate::exporter::{format_timestamp, load_manifest, safe_file_part, save_manifest};
use crate::models::{
    CourseSession, EmptyCheckRecord, MergePdfResult, PptManifestItem, PptProgressPayload,
    SyncLogPayload,
};
use crate::storage::resolve_safe_relative_pdf;
use crate::sync::annotate_sessions_with_manifest;
use crate::AppState;
use futures::stream::{self, StreamExt};
use image::codecs::jpeg::JpegEncoder;
use image::imageops::FilterType;
use regex::Regex;
use reqwest::header::{HeaderMap, HeaderValue, ACCEPT, AUTHORIZATION, COOKIE, REFERER, USER_AGENT};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;
use tokio::sync::RwLock;
use url::Url;

static PPT_TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

const FP_W: u32 = 32;
const FP_H: u32 = 18;
const FP_LEN: usize = (FP_W * FP_H) as usize;

#[cfg(windows)]
fn apply_no_window(cmd: &mut Command) {
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    cmd.creation_flags(CREATE_NO_WINDOW);
}

#[cfg(not(windows))]
fn apply_no_window(_cmd: &mut Command) {}

struct TempDirGuard {
    path: PathBuf,
}

impl TempDirGuard {
    fn create_in(parent: &Path, prefix: &str) -> Result<Self, String> {
        fs::create_dir_all(parent).map_err(|e| format!("无法创建 PPT 临时目录：{e}"))?;
        let seq = PPT_TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = parent.join(format!("{prefix}-{}-{seq}", std::process::id()));
        fs::create_dir_all(&dir).map_err(|e| format!("无法创建 PPT 工作目录：{e}"))?;
        Ok(Self { path: dir })
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn cleanup_stale_ppt_work_dirs(temp_root: &Path) {
    let my_prefix = format!(".ppt-work-{}-", std::process::id());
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
        if name.starts_with(".ppt-work-") && !name.starts_with(&my_prefix) {
            let _ = fs::remove_dir_all(&path);
        }
    }
}

pub fn ppt_relative_path(course: &CourseSession) -> String {
    format!(
        "{}/ppt/{}_{}_sub-{}.pdf",
        safe_file_part(&course.course_title),
        safe_file_part(&course.course_date),
        safe_file_part(&course.course_title),
        safe_file_part(&course.sub_id),
    )
}

fn emit_log(app: &AppHandle, level: &str, message: impl Into<String>) {
    let payload = SyncLogPayload {
        time: chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
        level: level.to_string(),
        message: message.into(),
    };
    let _ = app.emit("sync-log", payload);
}

fn emit_ppt_progress(app: &AppHandle, payload: PptProgressPayload) {
    let _ = app.emit("ppt-progress", payload);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct JpegHeaderInfo {
    pub width: u32,
    pub height: u32,
    pub components: u8,
    pub is_baseline_sequential: bool,
}

/// Inspects JPEG SOF markers so baseline/sequential RGB or Grayscale JPEGs can
/// be passed straight into PDF `/DCTDecode` with zero re-encoding quality loss.
pub fn inspect_jpeg_header(data: &[u8]) -> Option<JpegHeaderInfo> {
    if data.len() < 4 || data[0] != 0xFF || data[1] != 0xD8 {
        return None;
    }
    let mut i = 2usize;
    while i + 3 < data.len() {
        // Skip padding 0xFF bytes
        while i < data.len() && data[i] != 0xFF {
            i += 1;
        }
        while i < data.len() && data[i] == 0xFF {
            i += 1;
        }
        if i >= data.len() {
            break;
        }
        let marker = data[i];
        i += 1;
        // Standalone markers without length
        if marker == 0x00 || marker == 0x01 || (0xD0..=0xD9).contains(&marker) {
            if marker == 0xD9 {
                break;
            }
            continue;
        }
        if marker == 0xDA {
            // Start of scan — SOF must have appeared before SOS
            break;
        }
        if i + 2 > data.len() {
            break;
        }
        let seg_len = u16::from_be_bytes([data[i], data[i + 1]]) as usize;
        if seg_len < 2 || i + seg_len > data.len() {
            break;
        }
        // SOF markers: C0 (baseline), C1 (extended sequential), C2 (progressive), C3..
        if matches!(
            marker,
            0xC0 | 0xC1 | 0xC2 | 0xC3 | 0xC5 | 0xC6 | 0xC7 | 0xC9 | 0xCA | 0xCB | 0xCD | 0xCE | 0xCF
        ) {
            if seg_len < 8 {
                return None;
            }
            let precision = data[i + 2];
            let height = u16::from_be_bytes([data[i + 3], data[i + 4]]) as u32;
            let width = u16::from_be_bytes([data[i + 5], data[i + 6]]) as u32;
            let components = data[i + 7];
            if width == 0 || height == 0 {
                return None;
            }
            let is_baseline_sequential = matches!(marker, 0xC0 | 0xC1)
                && precision == 8
                && matches!(components, 1 | 3);
            return Some(JpegHeaderInfo {
                width,
                height,
                components,
                is_baseline_sequential,
            });
        }
        i += seg_len;
    }
    None
}

#[derive(Debug, Clone)]
pub struct PreparedSlide {
    pub jpeg_bytes: Vec<u8>,
    pub width_px: u32,
    pub height_px: u32,
    pub grayscale: bool,
    pub sha256: [u8; 32],
    pub fingerprint: [u8; FP_LEN],
    pub timestamp_sec: Option<f64>,
    pub note_text: Option<String>,
}

/// Validates and decodes a slide image (JPEG or PNG), computes a 32x18 grayscale
/// perceptual fingerprint for accurate deduplication, and preserves raw baseline
/// JPEG bytes untouched for lossless PDF embedding.
pub fn prepare_slide_image(
    raw_bytes: Vec<u8>,
    timestamp_sec: Option<f64>,
    note_text: Option<String>,
) -> Result<PreparedSlide, String> {
    if raw_bytes.len() < 128 {
        return Err("图片数据过小或已损坏".to_string());
    }

    let mut hasher = Sha256::new();
    hasher.update(&raw_bytes);
    let digest = hasher.finalize();
    let mut sha256 = [0u8; 32];
    sha256.copy_from_slice(&digest);

    let dyn_img = image::load_from_memory(&raw_bytes)
        .map_err(|e| format!("无法解码 PPT 图片：{e}"))?;
    let thumb = dyn_img
        .grayscale()
        .resize_exact(FP_W, FP_H, FilterType::Triangle)
        .to_luma8();
    let mut fingerprint = [0u8; FP_LEN];
    fingerprint.copy_from_slice(thumb.as_raw());

    let (jpeg_bytes, width_px, height_px, grayscale) =
        if let Some(info) = inspect_jpeg_header(&raw_bytes) {
            if info.is_baseline_sequential {
                (raw_bytes, info.width, info.height, info.components == 1)
            } else {
                let rgb = dyn_img.to_rgb8();
                let (w, h) = rgb.dimensions();
                let mut encoded = Vec::with_capacity(raw_bytes.len());
                let mut enc = JpegEncoder::new_with_quality(Cursor::new(&mut encoded), 92);
                enc.encode_image(&rgb)
                    .map_err(|e| format!("转码基线 JPEG 失败：{e}"))?;
                (encoded, w, h, false)
            }
        } else {
            let rgb = dyn_img.to_rgb8();
            let (w, h) = rgb.dimensions();
            let mut encoded = Vec::with_capacity((w * h / 6) as usize);
            let mut enc = JpegEncoder::new_with_quality(Cursor::new(&mut encoded), 92);
            enc.encode_image(&rgb)
                .map_err(|e| format!("将 PNG 转为 JPEG 失败：{e}"))?;
            (encoded, w, h, false)
        };

    Ok(PreparedSlide {
        jpeg_bytes,
        width_px,
        height_px,
        grayscale,
        sha256,
        fingerprint,
        timestamp_sec,
        note_text,
    })
}

/// Returns `(mean_abs_diff, changed_cell_ratio)` between two 32x18 grayscale fingerprints.
/// Ignores tiny JPEG compression noise (`|diff| < 12`) while staying sensitive to
/// single newly revealed bullet lines or formula updates (~3%+ of slide area).
pub fn fingerprint_distance(a: &[u8; FP_LEN], b: &[u8; FP_LEN]) -> (f64, f64) {
    let mut sum_abs: u64 = 0;
    let mut changed: usize = 0;
    for i in 0..FP_LEN {
        let d = a[i].abs_diff(b[i]);
        sum_abs += d as u64;
        if d >= 12 {
            changed += 1;
        }
    }
    let mad = (sum_abs as f64) / (FP_LEN as f64);
    let ratio = (changed as f64) / (FP_LEN as f64);
    (mad, ratio)
}

pub fn slides_are_similar(a: &PreparedSlide, b: &PreparedSlide) -> bool {
    if a.sha256 == b.sha256 {
        return true;
    }
    let (mad, ratio) = fingerprint_distance(&a.fingerprint, &b.fingerprint);
    mad < 2.2 && ratio < 0.025
}

/// Deduplicates classroom PPT slides:
/// - Always merges consecutive near-duplicate frames, keeping the **latest** frame's
///   image (so transitions/annotations are complete) while preserving the **earliest**
///   timestamp (exact time the teacher switched to that slide).
/// - When `global_dedup == true`, additionally drops any later slide matching an
///   already-kept slide anywhere earlier in the lecture.
pub fn deduplicate_slides(slides: Vec<PreparedSlide>, global_dedup: bool) -> Vec<PreparedSlide> {
    let mut adjacent_kept: Vec<PreparedSlide> = Vec::with_capacity(slides.len());
    for slide in slides {
        if let Some(prev) = adjacent_kept.last_mut() {
            if slides_are_similar(prev, &slide) {
                let first_ts = prev.timestamp_sec.or(slide.timestamp_sec);
                let note = slide.note_text.or_else(|| prev.note_text.take());
                *prev = PreparedSlide {
                    timestamp_sec: first_ts,
                    note_text: note,
                    ..slide
                };
                continue;
            }
        }
        adjacent_kept.push(slide);
    }

    if !global_dedup {
        return adjacent_kept;
    }

    let mut global_kept: Vec<PreparedSlide> = Vec::with_capacity(adjacent_kept.len());
    let mut seen_hashes: HashSet<[u8; 32]> = HashSet::with_capacity(adjacent_kept.len());
    for slide in adjacent_kept {
        if seen_hashes.contains(&slide.sha256) {
            continue;
        }
        if global_kept.iter().any(|existing| slides_are_similar(existing, &slide)) {
            continue;
        }
        seen_hashes.insert(slide.sha256);
        global_kept.push(slide);
    }
    global_kept
}

/// Normalizes platform `created_sec` values (which may be either elapsed seconds or
/// Unix epoch seconds) into classroom elapsed seconds `[0, ...)`.
pub fn normalize_slide_timestamps(
    raw_secs: &[Option<f64>],
    course_start_sec: Option<f64>,
) -> Vec<Option<f64>> {
    let first_epoch = raw_secs
        .iter()
        .flatten()
        .copied()
        .find(|s| *s > 1_000_000_000.0);

    raw_secs
        .iter()
        .map(|opt| {
            let s = (*opt)?;
            if s > 1_000_000_000.0 {
                let base = course_start_sec
                    .filter(|b| *b > 1_000_000_000.0 && *b <= s + 600.0)
                    .or(first_epoch)
                    .unwrap_or(s);
                Some((s - base).max(0.0))
            } else {
                Some(s.max(0.0))
            }
        })
        .collect()
}

#[derive(Debug, Clone)]
pub struct PdfSlidePage {
    pub jpeg_bytes: Vec<u8>,
    pub width_px: u32,
    pub height_px: u32,
    pub grayscale: bool,
    pub label: String,
}

#[derive(Debug, Clone)]
pub struct PdfChapter {
    pub title: String,
    pub pages: Vec<PdfSlidePage>,
}

/// Encodes a Unicode string as a PDF UTF-16BE hex string with BOM (`<FEFF...>`).
fn encode_pdf_utf16be_hex(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 4 + 6);
    out.push_str("<FEFF");
    for unit in s.encode_utf16() {
        out.push_str(&format!("{unit:04X}"));
    }
    out.push('>');
    out
}

fn decode_pdf_utf16be_hex(hex: &str) -> Option<String> {
    let cleaned = hex.trim();
    if cleaned.len() < 4 || cleaned.len() % 4 != 0 {
        return None;
    }
    let mut units = Vec::with_capacity(cleaned.len() / 4);
    for chunk in cleaned.as_bytes().chunks_exact(4) {
        let s = std::str::from_utf8(chunk).ok()?;
        let val = u16::from_str_radix(s, 16).ok()?;
        units.push(val);
    }
    let slice = if units.first() == Some(&0xFEFF) {
        &units[1..]
    } else {
        &units[..]
    };
    Some(String::from_utf16_lossy(slice))
}

fn slide_page_points(width_px: u32, height_px: u32) -> (f64, f64) {
    let w = (width_px.max(1)) as f64;
    let h = (height_px.max(1)) as f64;
    // Normalize longest side to 960 pt (standard 16:9 PowerPoint = 960 x 540 pt)
    let scale = 960.0 / w.max(h);
    ((w * scale).max(72.0), (h * scale).max(72.0))
}

/// Builds a compact, ISO 32000-1 compliant PDF 1.4 document with full-bleed
/// lossless `/DCTDecode` JPEG pages and UTF-16BE `/Outlines` bookmarks.
///
/// - When `nested_chapters == false` (single lesson): flat outline entries (`page.label`).
/// - When `nested_chapters == true` (merged course): 2-level outline tree
///   (`chapter.title` collapsed by default -> `page.label`).
pub fn build_pdf_document(
    doc_title: &str,
    chapters: &[PdfChapter],
    nested_chapters: bool,
) -> Result<Vec<u8>, String> {
    let total_pages: usize = chapters.iter().map(|c| c.pages.len()).sum();
    if total_pages == 0 {
        return Err("没有可写入 PDF 的幻灯片页面".to_string());
    }

    // Object numbering plan:
    // 1: Catalog
    // 2: Info
    // 3: Pages root
    // 4: Outlines root
    // For each page p in 0..total_pages:
    //   img_id = 5 + p*3
    //   content_id = 5 + p*3 + 1
    //   page_id = 5 + p*3 + 2
    // Then outline item objects starting at `outline_start = 5 + total_pages * 3`.
    let page_id_of = |p: usize| -> usize { 5 + p * 3 + 2 };
    let img_id_of = |p: usize| -> usize { 5 + p * 3 };
    let content_id_of = |p: usize| -> usize { 5 + p * 3 + 1 };
    let outline_start = 5 + total_pages * 3;

    struct OutlineObj {
        id: usize,
        title: String,
        parent: usize,
        prev: Option<usize>,
        next: Option<usize>,
        first: Option<usize>,
        last: Option<usize>,
        count: i64,
        dest_page_id: usize,
    }

    let mut outlines: Vec<OutlineObj> = Vec::new();
    let (root_first, root_last, root_count) = if nested_chapters {
        let non_empty: Vec<&PdfChapter> =
            chapters.iter().filter(|c| !c.pages.is_empty()).collect();
        let mut next_id = outline_start;
        let mut chapter_ids = Vec::with_capacity(non_empty.len());
        let mut child_id_groups: Vec<Vec<usize>> = Vec::with_capacity(non_empty.len());

        for ch in &non_empty {
            let cid = next_id;
            next_id += 1;
            chapter_ids.push(cid);
            let mut kids = Vec::with_capacity(ch.pages.len());
            for _ in &ch.pages {
                kids.push(next_id);
                next_id += 1;
            }
            child_id_groups.push(kids);
        }

        let rf = chapter_ids.first().copied();
        let rl = chapter_ids.last().copied();
        let rc = chapter_ids.len() as i64;

        let mut page_cursor = 0usize;
        for (ci, ch) in non_empty.iter().enumerate() {
            let cid = chapter_ids[ci];
            let kids = &child_id_groups[ci];
            let first_page_id = page_id_of(page_cursor);
            outlines.push(OutlineObj {
                id: cid,
                title: ch.title.clone(),
                parent: 4,
                prev: if ci > 0 { Some(chapter_ids[ci - 1]) } else { None },
                next: chapter_ids.get(ci + 1).copied(),
                first: kids.first().copied(),
                last: kids.last().copied(),
                // Negative count = collapsed chapter by default for clean multi-lecture overview
                count: -(kids.len() as i64),
                dest_page_id: first_page_id,
            });
            for (pi, page) in ch.pages.iter().enumerate() {
                let kid = kids[pi];
                outlines.push(OutlineObj {
                    id: kid,
                    title: page.label.clone(),
                    parent: cid,
                    prev: if pi > 0 { Some(kids[pi - 1]) } else { None },
                    next: kids.get(pi + 1).copied(),
                    first: None,
                    last: None,
                    count: 0,
                    dest_page_id: page_id_of(page_cursor + pi),
                });
            }
            page_cursor += ch.pages.len();
        }
        (rf, rl, rc)
    } else {
        let mut page_cursor = 0usize;
        for ch in chapters {
            for page in &ch.pages {
                let id = outline_start + page_cursor;
                outlines.push(OutlineObj {
                    id,
                    title: page.label.clone(),
                    parent: 4,
                    prev: if page_cursor > 0 { Some(id - 1) } else { None },
                    next: if page_cursor + 1 < total_pages {
                        Some(id + 1)
                    } else {
                        None
                    },
                    first: None,
                    last: None,
                    count: 0,
                    dest_page_id: page_id_of(page_cursor),
                });
                page_cursor += 1;
            }
        }
        (
            Some(outline_start),
            Some(outline_start + total_pages - 1),
            total_pages as i64,
        )
    };

    let max_obj_id = outline_start + outlines.len() - 1;
    let total_jpeg_bytes: usize = chapters
        .iter()
        .flat_map(|c| c.pages.iter())
        .map(|p| p.jpeg_bytes.len())
        .sum();
    let mut buf: Vec<u8> = Vec::with_capacity(total_jpeg_bytes + total_pages * 512 + 4096);
    let mut offsets: Vec<usize> = vec![0; max_obj_id + 1];

    // Binary header per PDF 1.4 spec
    buf.extend_from_slice(b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n");

    // 1: Catalog
    offsets[1] = buf.len();
    buf.extend_from_slice(
        b"1 0 obj\n<< /Type /Catalog /Pages 3 0 R /Outlines 4 0 R /PageMode /UseOutlines >>\nendobj\n",
    );

    // 2: Info
    offsets[2] = buf.len();
    let info_str = format!(
        "2 0 obj\n<< /Title {} /Creator {} /Producer {} >>\nendobj\n",
        encode_pdf_utf16be_hex(doc_title),
        encode_pdf_utf16be_hex("SCUT 课次转写台"),
        encode_pdf_utf16be_hex("SCUT Transcript Desk PDF Writer"),
    );
    buf.extend_from_slice(info_str.as_bytes());

    // 3: Pages root
    offsets[3] = buf.len();
    let mut kids_refs = String::with_capacity(total_pages * 10);
    for p in 0..total_pages {
        if p > 0 {
            kids_refs.push(' ');
        }
        kids_refs.push_str(&format!("{} 0 R", page_id_of(p)));
    }
    let pages_str = format!(
        "3 0 obj\n<< /Type /Pages /Kids [ {kids_refs} ] /Count {total_pages} >>\nendobj\n"
    );
    buf.extend_from_slice(pages_str.as_bytes());

    // 4: Outlines root
    offsets[4] = buf.len();
    let outlines_root = match (root_first, root_last) {
        (Some(f), Some(l)) => format!(
            "4 0 obj\n<< /Type /Outlines /First {f} 0 R /Last {l} 0 R /Count {root_count} >>\nendobj\n"
        ),
        _ => "4 0 obj\n<< /Type /Outlines /Count 0 >>\nendobj\n".to_string(),
    };
    buf.extend_from_slice(outlines_root.as_bytes());

    // Page triples (Image XObject, Content stream, Page dict)
    let mut p_idx = 0usize;
    for ch in chapters {
        for page in &ch.pages {
            let img_id = img_id_of(p_idx);
            let content_id = content_id_of(p_idx);
            let page_id = page_id_of(p_idx);
            let (w_pt, h_pt) = slide_page_points(page.width_px, page.height_px);
            let cs = if page.grayscale {
                "/DeviceGray"
            } else {
                "/DeviceRGB"
            };

            offsets[img_id] = buf.len();
            let img_hdr = format!(
                "{img_id} 0 obj\n<< /Type /XObject /Subtype /Image /Width {} /Height {} /ColorSpace {cs} /BitsPerComponent 8 /Filter /DCTDecode /Length {} >>\nstream\n",
                page.width_px,
                page.height_px,
                page.jpeg_bytes.len()
            );
            buf.extend_from_slice(img_hdr.as_bytes());
            buf.extend_from_slice(&page.jpeg_bytes);
            buf.extend_from_slice(b"\nendstream\nendobj\n");

            let content_body = format!("q\n{w_pt:.2} 0 0 {h_pt:.2} 0 0 cm\n/Im0 Do\nQ\n");
            offsets[content_id] = buf.len();
            let content_hdr = format!(
                "{content_id} 0 obj\n<< /Length {} >>\nstream\n{content_body}endstream\nendobj\n",
                content_body.len()
            );
            buf.extend_from_slice(content_hdr.as_bytes());

            offsets[page_id] = buf.len();
            let page_obj = format!(
                "{page_id} 0 obj\n<< /Type /Page /Parent 3 0 R /MediaBox [ 0 0 {w_pt:.2} {h_pt:.2} ] /Resources << /XObject << /Im0 {img_id} 0 R >> >> /Contents {content_id} 0 R >>\nendobj\n"
            );
            buf.extend_from_slice(page_obj.as_bytes());

            p_idx += 1;
        }
    }

    // Outline item objects
    for item in &outlines {
        offsets[item.id] = buf.len();
        let mut dict = format!(
            "{} 0 obj\n<< /Title {} /Parent {} 0 R /Dest [ {} 0 R /Fit ]",
            item.id,
            encode_pdf_utf16be_hex(&item.title),
            item.parent,
            item.dest_page_id
        );
        if let Some(prev) = item.prev {
            dict.push_str(&format!(" /Prev {prev} 0 R"));
        }
        if let Some(next) = item.next {
            dict.push_str(&format!(" /Next {next} 0 R"));
        }
        if let Some(first) = item.first {
            dict.push_str(&format!(" /First {first} 0 R"));
        }
        if let Some(last) = item.last {
            dict.push_str(&format!(" /Last {last} 0 R"));
        }
        if item.count != 0 {
            dict.push_str(&format!(" /Count {}", item.count));
        }
        dict.push_str(" >>\nendobj\n");
        buf.extend_from_slice(dict.as_bytes());
    }

    // Standard xref table (exact 20-byte entries)
    let xref_offset = buf.len();
    buf.extend_from_slice(format!("xref\n0 {}\n", max_obj_id + 1).as_bytes());
    buf.extend_from_slice(b"0000000000 65535 f \n");
    for offset in offsets.iter().skip(1) {
        buf.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
    }

    let trailer = format!(
        "trailer\n<< /Size {} /Root 1 0 R /Info 2 0 R >>\nstartxref\n{xref_offset}\n%%EOF\n",
        max_obj_id + 1
    );
    buf.extend_from_slice(trailer.as_bytes());
    Ok(buf)
}

/// Losslessly extracts embedded `/DCTDecode` JPEG slide pages and their UTF-16BE
/// outline titles from a single-lesson PDF generated by `build_pdf_document`,
/// enabling sub-second whole-course merging with zero re-encoding or re-downloading.
pub fn extract_slides_from_generated_pdf(pdf_bytes: &[u8]) -> Result<Vec<PdfSlidePage>, String> {
    static IMG_MARKER: &[u8] = b"/Type /XObject /Subtype /Image ";
    static STREAM_MARKER: &[u8] = b"\nstream\n";

    let mut pages: Vec<PdfSlidePage> = Vec::new();
    let mut cursor = 0usize;
    while cursor < pdf_bytes.len() {
        let Some(rel_pos) = find_subslice(&pdf_bytes[cursor..], IMG_MARKER) else {
            break;
        };
        let hdr_start = cursor + rel_pos;
        let Some(stream_rel) = find_subslice(&pdf_bytes[hdr_start..], STREAM_MARKER) else {
            break;
        };
        let hdr_slice = &pdf_bytes[hdr_start..hdr_start + stream_rel];
        let hdr_str = String::from_utf8_lossy(hdr_slice);

        let width_px = parse_pdf_uint(&hdr_str, "/Width").unwrap_or(0);
        let height_px = parse_pdf_uint(&hdr_str, "/Height").unwrap_or(0);
        let length = parse_pdf_uint(&hdr_str, "/Length").unwrap_or(0) as usize;
        let grayscale = hdr_str.contains("/DeviceGray");

        let data_start = hdr_start + stream_rel + STREAM_MARKER.len();
        if width_px == 0 || height_px == 0 || length == 0 || data_start + length > pdf_bytes.len() {
            return Err("单节 PDF 图像流结构损坏，请重新导出该课次 PPT".to_string());
        }
        let jpeg_bytes = pdf_bytes[data_start..data_start + length].to_vec();
        let page_num = pages.len() + 1;
        pages.push(PdfSlidePage {
            jpeg_bytes,
            width_px,
            height_px,
            grayscale,
            label: format!("P{page_num:02}"),
        });
        cursor = data_start + length;
    }

    if pages.is_empty() {
        return Err("未能在 PDF 中找到嵌入的幻灯片图像".to_string());
    }

    // Recover per-page bookmark titles written after the last image object
    if cursor < pdf_bytes.len() {
        let tail = String::from_utf8_lossy(&pdf_bytes[cursor..]);
        let titles = extract_leaf_outline_titles(&tail);
        if titles.len() == pages.len() {
            for (page, title) in pages.iter_mut().zip(titles.into_iter()) {
                if !title.is_empty() {
                    page.label = title;
                }
            }
        }
    }

    Ok(pages)
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || needle.len() > haystack.len() {
        return None;
    }
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn parse_pdf_uint(header: &str, key: &str) -> Option<u32> {
    let idx = header.find(key)?;
    let rest = header[idx + key.len()..].trim_start();
    let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    digits.parse::<u32>().ok()
}

fn extract_leaf_outline_titles(tail: &str) -> Vec<String> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| {
        Regex::new(r"<< /Title <([0-9A-Fa-f]+)> /Parent \d+ 0 R /Dest \[ \d+ 0 R /Fit \]([^>]*)>>")
            .unwrap()
    });
    let mut out = Vec::new();
    for caps in re.captures_iter(tail) {
        let rest = caps.get(2).map(|m| m.as_str()).unwrap_or("");
        if rest.contains("/First ") {
            continue;
        }
        if let Some(hex) = caps.get(1).map(|m| m.as_str()) {
            if let Some(decoded) = decode_pdf_utf16be_hex(hex) {
                out.push(decoded);
            }
        }
    }
    out
}

fn write_bytes_atomic(target: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("无法创建 PDF 输出目录：{e}"))?;
    }
    let tmp = target.with_extension(format!(
        "pdf.{}.{}.tmp",
        std::process::id(),
        PPT_TEMP_SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    fs::write(&tmp, bytes).map_err(|e| format!("写入临时 PDF 失败：{e}"))?;
    if target.exists() {
        let _ = fs::remove_file(target);
    }
    fs::rename(&tmp, target).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        format!("保存 PDF 文件失败：{e}")
    })
}

fn is_same_site_host(base_url: &str, image_url: &str) -> bool {
    let Ok(base) = Url::parse(base_url) else {
        return false;
    };
    let Ok(img) = Url::parse(image_url) else {
        return false;
    };
    let (Some(bh), Some(ih)) = (base.host_str(), img.host_str()) else {
        return false;
    };
    let bh = bh.to_lowercase();
    let ih = ih.to_lowercase();
    ih == bh || ih.ends_with(&format!(".{bh}")) || (bh.ends_with(".scut.edu.cn") && ih.ends_with(".scut.edu.cn"))
}

fn build_image_http_client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(12))
        .timeout(Duration::from_secs(30))
        .build()
        .map_err(|e| format!("初始化图片下载客户端失败：{e}"))
}

async fn download_slide_image(
    client: &reqwest::Client,
    base_url: &str,
    cookie_header: &str,
    auth_user: Option<&PlayAuthUser>,
    slide: &PptSlideItem,
) -> Result<Vec<u8>, String> {
    let candidates: Vec<&str> = match slide.thumb_url.as_deref() {
        Some(t) if !t.is_empty() && t != slide.image_url => vec![slide.image_url.as_str(), t],
        _ => vec![slide.image_url.as_str()],
    };

    let mut last_err = String::from("下载失败");
    for raw_url in candidates {
        let same_site = is_same_site_host(base_url, raw_url);
        for signed_attempt in [false, true] {
            if signed_attempt && !same_site {
                break;
            }
            let req_url = if signed_attempt {
                if let Some(u) = auth_user {
                    sign_play_auth_url(raw_url, u, next_play_auth_timestamp())
                } else {
                    append_client_uuid(raw_url)
                }
            } else {
                raw_url.to_string()
            };

            let mut headers = HeaderMap::new();
            headers.insert(USER_AGENT, HeaderValue::from_static(BROWSER_UA));
            headers.insert(ACCEPT, HeaderValue::from_static("image/avif,image/webp,image/*,*/*;q=0.8"));
            if let Ok(r) = HeaderValue::from_str(&format!("{}/", base_url.trim_end_matches('/'))) {
                headers.insert(REFERER, r);
            }
            if same_site && !cookie_header.is_empty() {
                if let Ok(c) = HeaderValue::from_str(cookie_header) {
                    headers.insert(COOKIE, c);
                }
                if let Some(tok) = extract_bearer_token_from_cookie(cookie_header) {
                    if let Ok(a) = HeaderValue::from_str(&format!("Bearer {tok}")) {
                        headers.insert(AUTHORIZATION, a);
                    }
                }
            }

            match client.get(&req_url).headers(headers).send().await {
                Ok(resp) => {
                    let status = resp.status();
                    if status.is_success() {
                        match resp.bytes().await {
                            Ok(b) if b.len() >= 128 => return Ok(b.to_vec()),
                            Ok(_) => last_err = "图片响应内容为空".to_string(),
                            Err(e) => last_err = format!("读取图片字节失败：{e}"),
                        }
                    } else if matches!(status.as_u16(), 403 | 500) && !signed_attempt && same_site {
                        last_err = format!("HTTP {status}");
                        continue;
                    } else {
                        last_err = format!("HTTP {status}");
                        break;
                    }
                }
                Err(e) => {
                    last_err = format!("网络请求错误：{e}");
                    break;
                }
            }
        }
    }

    Err(last_err)
}

async fn ensure_cookie_for_ppt(
    app: &AppHandle,
    state: &AppState,
    mode: &str,
    total: usize,
) -> Result<String, String> {
    if let Some(cookie) = state.cookie_header.read().await.clone() {
        if !cookie.is_empty() {
            return Ok(cookie);
        }
    }
    emit_ppt_progress(
        app,
        PptProgressPayload {
            running: true,
            stage: "auth".to_string(),
            mode: mode.to_string(),
            item_index: 0,
            item_total: total,
            current_title: String::new(),
            percent: 2,
            message: "正在校验百步梯登录态...".to_string(),
            completed_count: 0,
            skipped_count: 0,
            failed_count: 0,
            failures: Vec::new(),
        },
    );
    let status = check_auth_status(app, state, true).await;
    if status.logged_in {
        if let Some(cookie) = state.cookie_header.read().await.clone() {
            return Ok(cookie);
        }
    }
    open_login_window_and_wait(app, state, false).await
}

fn parse_ffmpeg_time_secs(line: &str) -> Option<f64> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| Regex::new(r"(?:out_)?time=(\d{2}):(\d{2}):(\d{2}(?:\.\d+)?)").unwrap());
    let caps = re.captures(line)?;
    let h: f64 = caps.get(1)?.as_str().parse().ok()?;
    let m: f64 = caps.get(2)?.as_str().parse().ok()?;
    let s: f64 = caps.get(3)?.as_str().parse().ok()?;
    Some(h * 3600.0 + m * 60.0 + s)
}

fn parse_ffmpeg_duration_secs(line: &str) -> Option<f64> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| Regex::new(r"Duration:\s*(\d{2}):(\d{2}):(\d{2}(?:\.\d+)?)").unwrap());
    let caps = re.captures(line)?;
    let h: f64 = caps.get(1)?.as_str().parse().ok()?;
    let m: f64 = caps.get(2)?.as_str().parse().ok()?;
    let s: f64 = caps.get(3)?.as_str().parse().ok()?;
    Some(h * 3600.0 + m * 60.0 + s)
}

#[allow(clippy::too_many_arguments)]
async fn extract_frames_from_replay_video(
    app: &AppHandle,
    state: &AppState,
    api_client: &reqwest::Client,
    base_url: &str,
    cookie_lock: &Arc<RwLock<String>>,
    auth_user_lock: &Arc<RwLock<Option<PlayAuthUser>>>,
    ffmpeg: &Path,
    course: &CourseSession,
    interval_secs: u64,
    item_idx: usize,
    total: usize,
    completed_count: usize,
    skipped_count: usize,
    failed_count: usize,
    failures: &[String],
) -> Result<Vec<PreparedSlide>, String> {
    let label = format!("{} ({})", course.course_title, course.course_date);
    let temp_root = state.paths.base_dir.join("state");
    let work_dir = TempDirGuard::create_in(&temp_root, ".ppt-work")?;
    let referer = format!("{}/", base_url.trim_end_matches('/'));
    let interval = interval_secs.clamp(2, 30);

    let mut last_err = String::new();
    let mut extracted_ok = false;

    for attempt in 1..=3 {
        if state.cancel_flag.load(Ordering::SeqCst) {
            return Err("已取消 PPT 导出任务".to_string());
        }
        if attempt > 1 {
            tokio::time::sleep(Duration::from_millis(1250)).await;
        }

        let cookie = cookie_lock.read().await.clone();
        let cached_user = auth_user_lock.read().await.clone();
        let stream_res = get_replay_stream_for_video_ppt(
            api_client,
            base_url,
            &cookie,
            &course.sub_id,
            course.course_id.as_deref(),
            cached_user.as_ref(),
        )
        .await;

        let stream_info = match stream_res {
            Ok((info, user_opt)) => {
                if let Some(u) = user_opt {
                    *auth_user_lock.write().await = Some(u.clone());
                    *state.play_auth_user.write().await = Some(u);
                }
                info
            }
            Err(ApiError::AuthRequired(_)) => {
                let refreshed = open_login_window_and_wait(app, state, false).await?;
                *cookie_lock.write().await = refreshed.clone();
                let (info, user_opt) = get_replay_stream_for_video_ppt(
                    api_client,
                    base_url,
                    &refreshed,
                    &course.sub_id,
                    course.course_id.as_deref(),
                    None,
                )
                .await
                .map_err(|e| format!("获取回放流失败：{e}"))?;
                if let Some(u) = user_opt {
                    *auth_user_lock.write().await = Some(u.clone());
                    *state.play_auth_user.write().await = Some(u);
                }
                info
            }
            Err(e) => {
                last_err = e.to_string();
                continue;
            }
        };

        // Clear any partial frames from previous failed attempt
        if let Ok(entries) = fs::read_dir(work_dir.path()) {
            for ent in entries.flatten() {
                let _ = fs::remove_file(ent.path());
            }
        }

        let out_pattern = work_dir.path().join("frame_%05d.jpg");
        let mut cmd = Command::new(ffmpeg);
        apply_no_window(&mut cmd);
        cmd.arg("-hide_banner")
            .arg("-loglevel")
            .arg("info")
            .arg("-nostats")
            .arg("-progress")
            .arg("pipe:2")
            .arg("-protocol_whitelist")
            .arg("file,http,https,tcp,tls,crypto")
            .arg("-rw_timeout")
            .arg("20000000")
            .arg("-icy")
            .arg("0")
            .arg("-user_agent")
            .arg(BROWSER_UA)
            .arg("-referer")
            .arg(&referer);
        let cur_cookie = cookie_lock.read().await.clone();
        if stream_info.needs_credentials || is_same_site_host(base_url, &stream_info.url) {
            if !cur_cookie.is_empty() {
                cmd.arg("-headers").arg(format!("Cookie: {cur_cookie}\r\n"));
            }
        }
        cmd.arg("-i")
            .arg(&stream_info.url)
            .arg("-an")
            .arg("-vf")
            .arg(format!("fps=1/{interval}"))
            .arg("-q:v")
            .arg("3")
            .arg("-y")
            .arg(out_pattern.to_string_lossy().to_string())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());

        emit_ppt_progress(
            app,
            PptProgressPayload {
                running: true,
                stage: "extracting".to_string(),
                mode: "video_fallback".to_string(),
                item_index: item_idx,
                item_total: total,
                current_title: label.clone(),
                percent: (((item_idx - 1) as f64 / total as f64) * 100.0).round() as u8,
                message: format!("正在从回放视频按每 {interval} 秒抽帧..."),
                completed_count,
                skipped_count,
                failed_count,
                failures: failures.to_vec(),
            },
        );

        let mut child = cmd.spawn().map_err(|e| format!("启动 ffmpeg 失败：{e}"))?;
        let stderr = child
            .stderr
            .take()
            .ok_or_else(|| "无法读取 ffmpeg 输出".to_string())?;
        let mut reader = BufReader::new(stderr);
        let mut line_buf = Vec::new();
        let mut expected_dur: Option<f64> = None;
        let mut last_secs = 0.0f64;
        let mut last_progress = Instant::now();
        let mut last_emit = Instant::now() - Duration::from_secs(1);
        let mut err_lines: Vec<String> = Vec::new();

        loop {
            if state.cancel_flag.load(Ordering::SeqCst) {
                let _ = child.kill().await;
                return Err("已取消 PPT 导出任务".to_string());
            }
            line_buf.clear();
            tokio::select! {
                res = reader.read_until(b'\n', &mut line_buf) => {
                    match res {
                        Ok(0) => break,
                        Ok(_) => {
                            let line = String::from_utf8_lossy(&line_buf)
                                .trim_end_matches(&['\r', '\n'][..])
                                .to_string();
                            if expected_dur.is_none() {
                                if let Some(d) = parse_ffmpeg_duration_secs(&line) {
                                    if d > 0.0 {
                                        expected_dur = Some(d);
                                    }
                                }
                            }
                            if let Some(ts) = parse_ffmpeg_time_secs(&line) {
                                if ts > last_secs {
                                    last_secs = ts;
                                    last_progress = Instant::now();
                                }
                                if last_emit.elapsed() >= Duration::from_millis(450) {
                                    last_emit = Instant::now();
                                    let ratio = expected_dur
                                        .filter(|d| *d > 1.0)
                                        .map(|d| (last_secs / d).clamp(0.0, 1.0))
                                        .unwrap_or(0.35);
                                    let overall = ((((item_idx - 1) as f64) + ratio * 0.8) / (total as f64) * 100.0)
                                        .round()
                                        .clamp(1.0, 99.0) as u8;
                                    let msg = if let Some(d) = expected_dur {
                                        format!(
                                            "正在从回放视频抽帧（{} / {}）...",
                                            format_timestamp(Some(last_secs)),
                                            format_timestamp(Some(d))
                                        )
                                    } else {
                                        format!("正在从回放视频抽帧（已至 {}）...", format_timestamp(Some(last_secs)))
                                    };
                                    emit_ppt_progress(
                                        app,
                                        PptProgressPayload {
                                            running: true,
                                            stage: "extracting".to_string(),
                                            mode: "video_fallback".to_string(),
                                            item_index: item_idx,
                                            item_total: total,
                                            current_title: label.clone(),
                                            percent: overall,
                                            message: msg,
                                            completed_count,
                                            skipped_count,
                                            failed_count,
                                            failures: failures.to_vec(),
                                        },
                                    );
                                }
                            } else if line.contains("Error") || line.contains("HTTP") || line.contains("Failed") {
                                err_lines.push(line);
                                if err_lines.len() > 5 {
                                    err_lines.remove(0);
                                }
                            }
                        }
                        Err(_) => break,
                    }
                }
                _ = tokio::time::sleep(Duration::from_millis(200)) => {
                    if state.cancel_flag.load(Ordering::SeqCst) {
                        let _ = child.kill().await;
                        return Err("已取消 PPT 导出任务".to_string());
                    }
                    if last_progress.elapsed() >= Duration::from_secs(35) {
                        let _ = child.kill().await;
                        err_lines.push("视频抽帧停滞超过 35 秒".to_string());
                        break;
                    }
                }
            }
        }

        let status = child.wait().await.map_err(|e| format!("等待 ffmpeg 失败：{e}"))?;
        let frame_count = fs::read_dir(work_dir.path())
            .map(|rd| {
                rd.flatten()
                    .filter(|e| e.path().extension().and_then(|s| s.to_str()) == Some("jpg"))
                    .count()
            })
            .unwrap_or(0);

        let complete_enough = match expected_dur {
            Some(exp) if exp >= 60.0 => last_secs + 30.0 >= exp,
            _ => status.success(),
        };

        if frame_count > 0 && status.success() && complete_enough {
            extracted_ok = true;
            break;
        }
        last_err = if !err_lines.is_empty() {
            err_lines.join(" | ")
        } else if let Some(exp) = expected_dur {
            format!(
                "视频流提前中断（仅抽帧至 {} / {}）",
                format_timestamp(Some(last_secs)),
                format_timestamp(Some(exp))
            )
        } else {
            "ffmpeg 未能抽取有效画面帧".to_string()
        };
    }

    if !extracted_ok {
        return Err(format!("视频抽帧失败（已重试 3 次）：{last_err}"));
    }

    let mut frame_paths: Vec<PathBuf> = fs::read_dir(work_dir.path())
        .map_err(|e| format!("读取抽帧目录失败：{e}"))?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("jpg"))
        .collect();
    frame_paths.sort();

    if frame_paths.is_empty() {
        return Err("未能从回放视频中抽取到画面帧".to_string());
    }

    emit_ppt_progress(
        app,
        PptProgressPayload {
            running: true,
            stage: "dedup".to_string(),
            mode: "video_fallback".to_string(),
            item_index: item_idx,
            item_total: total,
            current_title: label.clone(),
            percent: ((((item_idx - 1) as f64) + 0.88) / (total as f64) * 100.0)
                .round()
                .clamp(1.0, 99.0) as u8,
            message: format!("正在分析 {} 帧画面并智能去重...", frame_paths.len()),
            completed_count,
            skipped_count,
            failed_count,
            failures: failures.to_vec(),
        },
    );

    let cancel_flag = state.cancel_flag.clone();
    let prepared = tokio::task::spawn_blocking(move || -> Result<Vec<PreparedSlide>, String> {
        let mut out = Vec::with_capacity(frame_paths.len());
        for (i, path) in frame_paths.iter().enumerate() {
            if cancel_flag.load(Ordering::SeqCst) {
                return Err("已取消 PPT 导出任务".to_string());
            }
            if let Ok(bytes) = fs::read(path) {
                let ts = (i as f64) * (interval as f64);
                if let Ok(slide) = prepare_slide_image(bytes, Some(ts), None) {
                    out.push(slide);
                }
            }
        }
        Ok(out)
    })
    .await
    .map_err(|e| format!("抽帧分析线程异常：{e}"))??;

    Ok(prepared)
}

pub async fn spawn_export_ppt_sessions(
    app: AppHandle,
    state: AppState,
    sessions: Vec<CourseSession>,
    mode: String,
) -> Result<(), String> {
    if sessions.is_empty() {
        return Err("请至少选择一节课次导出 PPT".to_string());
    }
    let normalized_mode = if mode == "video_fallback" {
        "video_fallback".to_string()
    } else {
        "platform".to_string()
    };

    let config_snapshot = state.config.read().await.clone();
    let ffmpeg_opt = if normalized_mode == "video_fallback" {
        let ff = state.paths.resolve_ffmpeg(&config_snapshot.asr).ok_or_else(|| {
            "未检测到 ffmpeg，无法从回放视频抽帧。请先在“设置 → 语音识别”中一键下载 ffmpeg 组件。"
                .to_string()
        })?;
        Some(ff)
    } else {
        None
    };

    if state
        .task_running
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return Err("已有同步、语音识别或 PPT 导出任务正在运行".to_string());
    }
    state.cancel_flag.store(false, Ordering::SeqCst);

    tauri::async_runtime::spawn(async move {
        let total = sessions.len();
        let mut completed_count = 0usize;
        let mut skipped_count = 0usize;
        let mut failed_count = 0usize;
        let mut failures: Vec<String> = Vec::new();

        let run_result: Result<(), String> = async {
            cleanup_stale_ppt_work_dirs(&state.paths.base_dir.join("state"));
            let config = state.config.read().await.clone();
            let base_url = config.base_url.clone();
            let output_dir = state.paths.resolve_output_dir(&config.output_dir);
            let global_dedup = config.ppt_global_dedup;
            let interval_secs = config.ppt_video_interval_secs.clamp(2, 30);

            let api_client = build_http_client(&base_url)?;
            let img_client = build_image_http_client()?;

            let initial_cookie = ensure_cookie_for_ppt(&app, &state, &normalized_mode, total).await?;
            let cookie_lock = Arc::new(RwLock::new(initial_cookie));
            let initial_play_user = state.play_auth_user.read().await.clone();
            let auth_user_lock = Arc::new(RwLock::new(initial_play_user));
            let mut manifest = load_manifest(&state.paths.manifest_file)?;

            emit_log(
                &app,
                "info",
                format!(
                    "开始导出课堂 PPT 为 PDF（{} · 共 {total} 节 · {}）",
                    if normalized_mode == "video_fallback" {
                        "回放视频抽帧兜底"
                    } else {
                        "平台翻页抓拍"
                    },
                    if global_dedup {
                        "严格全局去重"
                    } else {
                        "相邻相似去重"
                    }
                ),
            );

            for (i, mut course) in sessions.into_iter().enumerate() {
                if state.cancel_flag.load(Ordering::SeqCst) {
                    return Err("已取消 PPT 导出任务".to_string());
                }
                let item_idx = i + 1;
                let label = format!("{} ({})", course.course_title, course.course_date);
                let base_pct = (((i as f64) / (total as f64)) * 100.0).round() as u8;

                if normalized_mode == "platform" {
                    emit_ppt_progress(
                        &app,
                        PptProgressPayload {
                            running: true,
                            stage: "fetching".to_string(),
                            mode: normalized_mode.clone(),
                            item_index: item_idx,
                            item_total: total,
                            current_title: label.clone(),
                            percent: base_pct.max(3),
                            message: "正在查询百步梯平台 PPT 翻页抓拍记录...".to_string(),
                            completed_count,
                            skipped_count,
                            failed_count,
                            failures: failures.clone(),
                        },
                    );

                    let cookie_now = cookie_lock.read().await.clone();
                    let list_res = get_session_ppt_list(
                        &api_client,
                        &base_url,
                        &cookie_now,
                        &course.sub_id,
                        course.course_id.as_deref(),
                    )
                    .await;

                    let (raw_slides, resolved_cid, resolved_start_sec) = match list_res {
                        Ok(tuple) => tuple,
                        Err(ApiError::AuthRequired(_)) => {
                            let refreshed = open_login_window_and_wait(&app, &state, false).await?;
                            *cookie_lock.write().await = refreshed.clone();
                            match get_session_ppt_list(
                                &api_client,
                                &base_url,
                                &refreshed,
                                &course.sub_id,
                                course.course_id.as_deref(),
                            )
                            .await
                            {
                                Ok(t) => t,
                                Err(e) => {
                                    failed_count += 1;
                                    let reason = format!("{label}：查询 PPT 列表失败（{e}）");
                                    failures.push(reason.clone());
                                    emit_log(&app, "error", reason);
                                    continue;
                                }
                            }
                        }
                        Err(e) => {
                            failed_count += 1;
                            let reason = format!("{label}：查询 PPT 列表失败（{e}）");
                            failures.push(reason.clone());
                            emit_log(&app, "error", reason);
                            continue;
                        }
                    };

                    if course.course_id.is_none() {
                        course.course_id = resolved_cid.clone();
                    }
                    let start_sec = course.start_sec.or(resolved_start_sec);

                    if raw_slides.is_empty() {
                        skipped_count += 1;
                        let reason = format!(
                            "{label}：平台暂无 PPT 翻页抓拍（可点击该课次“抽帧 PPT”从回放视频提取）"
                        );
                        failures.push(reason.clone());
                        if !manifest.ppt_items.contains_key(&course.sub_id) {
                            manifest.ppt_empty_checked.insert(
                                course.sub_id.clone(),
                                EmptyCheckRecord {
                                    course_title: course.course_title.clone(),
                                    course_date: course.course_date.clone(),
                                    checked_at: chrono::Utc::now()
                                        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
                                },
                            );
                            let _ = save_manifest(&state.paths.manifest_file, &manifest);
                            let mut cached = state.cached_courses.write().await;
                            if let Some(cid) = resolved_cid {
                                if let Some(s) = cached.iter_mut().find(|c| c.sub_id == course.sub_id) {
                                    s.course_id = Some(cid);
                                }
                            }
                            annotate_sessions_with_manifest(&mut cached, &manifest, &output_dir);
                            if !cached.is_empty() {
                                let _ = state.paths.save_courses_cache(&cached);
                            }
                        }
                        emit_log(&app, "warn", reason);
                        continue;
                    }

                    // Ensure PlayAuthUser is cached if any slide URL sits on same domain
                    if raw_slides
                        .iter()
                        .any(|s| is_same_site_host(&base_url, &s.image_url))
                        && auth_user_lock.read().await.is_none()
                    {
                        let ck = cookie_lock.read().await.clone();
                        if let Some(u) = get_play_auth_user(&api_client, &base_url, &ck).await {
                            *auth_user_lock.write().await = Some(u.clone());
                            *state.play_auth_user.write().await = Some(u);
                        }
                    }

                    let slide_total = raw_slides.len();
                    let raw_secs: Vec<Option<f64>> =
                        raw_slides.iter().map(|s| s.created_sec).collect();
                    let norm_secs = normalize_slide_timestamps(&raw_secs, start_sec);
                    let cookie_snap = cookie_lock.read().await.clone();
                    let user_snap = auth_user_lock.read().await.clone();
                    let done_counter = Arc::new(AtomicUsize::new(0));
                    let cancel_ref = state.cancel_flag.clone();

                    emit_ppt_progress(
                        &app,
                        PptProgressPayload {
                            running: true,
                            stage: "downloading".to_string(),
                            mode: normalized_mode.clone(),
                            item_index: item_idx,
                            item_total: total,
                            current_title: label.clone(),
                            percent: base_pct.max(5),
                            message: format!("发现 {slide_total} 张平台 PPT 抓拍，正在高速下载..."),
                            completed_count,
                            skipped_count,
                            failed_count,
                            failures: failures.clone(),
                        },
                    );

                    let mut downloaded: Vec<(usize, Result<Vec<u8>, String>, Option<f64>, Option<String>)> =
                        stream::iter(
                            raw_slides
                                .into_iter()
                                .zip(norm_secs.into_iter())
                                .enumerate()
                                .map(|(idx, (slide, ts))| {
                                    let cli = img_client.clone();
                                    let b = base_url.clone();
                                    let ck = cookie_snap.clone();
                                    let usr = user_snap.clone();
                                    let app_c = app.clone();
                                    let cnt = done_counter.clone();
                                    let cancel = cancel_ref.clone();
                                    let lbl = label.clone();
                                    let mode_c = normalized_mode.clone();
                                    let fails_c = failures.clone();
                                    async move {
                                        if cancel.load(Ordering::SeqCst) {
                                            return (
                                                idx,
                                                Err("已取消".to_string()),
                                                ts,
                                                slide.note_text,
                                            );
                                        }
                                        let note = slide.note_text.clone();
                                        let res = download_slide_image(
                                            &cli,
                                            &b,
                                            &ck,
                                            usr.as_ref(),
                                            &slide,
                                        )
                                        .await;
                                        let finished = cnt.fetch_add(1, Ordering::Relaxed) + 1;
                                        if finished == slide_total || finished % 5 == 0 {
                                            let frac = (finished as f64) / (slide_total as f64);
                                            let pct = ((((item_idx - 1) as f64) + frac * 0.72)
                                                / (total as f64)
                                                * 100.0)
                                                .round()
                                                .clamp(2.0, 99.0)
                                                as u8;
                                            emit_ppt_progress(
                                                &app_c,
                                                PptProgressPayload {
                                                    running: true,
                                                    stage: "downloading".to_string(),
                                                    mode: mode_c,
                                                    item_index: item_idx,
                                                    item_total: total,
                                                    current_title: lbl,
                                                    percent: pct,
                                                    message: format!(
                                                        "正在下载 PPT 抓拍（{finished} / {slide_total}）..."
                                                    ),
                                                    completed_count,
                                                    skipped_count,
                                                    failed_count,
                                                    failures: fails_c,
                                                },
                                            );
                                        }
                                        (idx, res, ts, note)
                                    }
                                }),
                        )
                        .buffer_unordered(6)
                        .collect()
                        .await;

                    if state.cancel_flag.load(Ordering::SeqCst) {
                        return Err("已取消 PPT 导出任务".to_string());
                    }

                    downloaded.sort_by_key(|(idx, _, _, _)| *idx);
                    let mut raw_ok = Vec::with_capacity(downloaded.len());
                    let mut dl_err_sample: Option<String> = None;
                    for (_, res, ts, note) in downloaded {
                        match res {
                            Ok(bytes) => raw_ok.push((bytes, ts, note)),
                            Err(e) => {
                                if dl_err_sample.is_none() {
                                    dl_err_sample = Some(e);
                                }
                            }
                        }
                    }

                    if raw_ok.is_empty() {
                        failed_count += 1;
                        let detail = dl_err_sample.unwrap_or_else(|| "图片全部下载失败".to_string());
                        let reason = format!("{label}：PPT 图片下载失败（{detail}）");
                        failures.push(reason.clone());
                        emit_log(&app, "error", reason);
                        continue;
                    }

                    emit_ppt_progress(
                        &app,
                        PptProgressPayload {
                            running: true,
                            stage: "dedup".to_string(),
                            mode: normalized_mode.clone(),
                            item_index: item_idx,
                            item_total: total,
                            current_title: label.clone(),
                            percent: ((((item_idx - 1) as f64) + 0.82) / (total as f64) * 100.0)
                                .round()
                                .clamp(2.0, 99.0) as u8,
                            message: format!(
                                "正在对 {} 张抓拍执行{}并生成无损 PDF...",
                                raw_ok.len(),
                                if global_dedup { "严格全局去重" } else { "相邻相似去重" }
                            ),
                            completed_count,
                            skipped_count,
                            failed_count,
                            failures: failures.clone(),
                        },
                    );

                    let raw_count = raw_ok.len();
                    let doc_title = format!("{} {}", course.course_title, course.course_date);
                    let built = tokio::task::spawn_blocking(move || -> Result<(Vec<u8>, usize), String> {
                        let mut prepared = Vec::with_capacity(raw_ok.len());
                        for (bytes, ts, note) in raw_ok {
                            if let Ok(p) = prepare_slide_image(bytes, ts, note) {
                                prepared.push(p);
                            }
                        }
                        let deduped = deduplicate_slides(prepared, global_dedup);
                        if deduped.is_empty() {
                            return Err("未能解码出有效的 PPT 图片".to_string());
                        }
                        let count = deduped.len();
                        let pages: Vec<PdfSlidePage> = deduped
                            .into_iter()
                            .enumerate()
                            .map(|(pi, s)| {
                                let label = if s.timestamp_sec.is_some() {
                                    format!("P{:02} · {}", pi + 1, format_timestamp(s.timestamp_sec))
                                } else {
                                    format!("P{:02}", pi + 1)
                                };
                                PdfSlidePage {
                                    jpeg_bytes: s.jpeg_bytes,
                                    width_px: s.width_px,
                                    height_px: s.height_px,
                                    grayscale: s.grayscale,
                                    label,
                                }
                            })
                            .collect();
                        let chapter = PdfChapter {
                            title: doc_title.clone(),
                            pages,
                        };
                        let pdf = build_pdf_document(&doc_title, &[chapter], false)?;
                        Ok((pdf, count))
                    })
                    .await
                    .map_err(|e| format!("PDF 生成线程异常：{e}"))?;

                    match built {
                        Ok((pdf_bytes, page_count)) => {
                            let rel = ppt_relative_path(&course);
                            let full_path = output_dir.join(&rel);
                            if let Err(e) = write_bytes_atomic(&full_path, &pdf_bytes) {
                                failed_count += 1;
                                let reason = format!("{label}：{e}");
                                failures.push(reason.clone());
                                emit_log(&app, "error", reason);
                                continue;
                            }
                            let now_iso = chrono::Utc::now()
                                .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
                            manifest.ppt_items.insert(
                                course.sub_id.clone(),
                                PptManifestItem {
                                    file: rel.clone(),
                                    course_title: course.course_title.clone(),
                                    course_date: course.course_date.clone(),
                                    page_count,
                                    updated_at: now_iso,
                                    source: Some("platform_ppt".to_string()),
                                },
                            );
                            manifest.ppt_empty_checked.remove(&course.sub_id);
                            save_manifest(&state.paths.manifest_file, &manifest)?;
                            {
                                let mut cached = state.cached_courses.write().await;
                                if let Some(cid) = resolved_cid {
                                    if let Some(s) = cached.iter_mut().find(|c| c.sub_id == course.sub_id) {
                                        s.course_id = Some(cid);
                                    }
                                }
                                annotate_sessions_with_manifest(&mut cached, &manifest, &output_dir);
                                if !cached.is_empty() {
                                    let _ = state.paths.save_courses_cache(&cached);
                                }
                            }
                            completed_count += 1;
                            let size_mb = (pdf_bytes.len() as f64) / (1024.0 * 1024.0);
                            let dropped = raw_count.saturating_sub(page_count);
                            emit_log(
                                &app,
                                "success",
                                format!(
                                    "PPT 导出完成：{label} → {page_count} 页（已去重 {dropped} 张，{size_mb:.2} MB）"
                                ),
                            );
                            emit_ppt_progress(
                                &app,
                                PptProgressPayload {
                                    running: true,
                                    stage: "building".to_string(),
                                    mode: normalized_mode.clone(),
                                    item_index: item_idx,
                                    item_total: total,
                                    current_title: label.clone(),
                                    percent: (((item_idx as f64) / (total as f64)) * 100.0)
                                        .round()
                                        .clamp(1.0, 99.0)
                                        as u8,
                                    message: format!("已保存 {page_count} 页（{size_mb:.2} MB）"),
                                    completed_count,
                                    skipped_count,
                                    failed_count,
                                    failures: failures.clone(),
                                },
                            );
                        }
                        Err(e) => {
                            failed_count += 1;
                            let reason = format!("{label}：生成 PDF 失败（{e}）");
                            failures.push(reason.clone());
                            emit_log(&app, "error", reason);
                        }
                    }
                } else {
                    // Manual ffmpeg video frame extraction fallback (strictly serial single download!)
                    let ffmpeg = ffmpeg_opt.as_ref().unwrap();
                    let raw_prepared = match extract_frames_from_replay_video(
                        &app,
                        &state,
                        &api_client,
                        &base_url,
                        &cookie_lock,
                        &auth_user_lock,
                        ffmpeg,
                        &course,
                        interval_secs,
                        item_idx,
                        total,
                        completed_count,
                        skipped_count,
                        failed_count,
                        &failures,
                    )
                    .await
                    {
                        Ok(list) => list,
                        Err(e) => {
                            if state.cancel_flag.load(Ordering::SeqCst) {
                                return Err("已取消 PPT 导出任务".to_string());
                            }
                            failed_count += 1;
                            let reason = format!("{label}：{e}");
                            failures.push(reason.clone());
                            emit_log(&app, "error", reason);
                            continue;
                        }
                    };

                    let raw_count = raw_prepared.len();
                    let doc_title = format!("{} {}", course.course_title, course.course_date);
                    let built = tokio::task::spawn_blocking(move || -> Result<(Vec<u8>, usize), String> {
                        let deduped = deduplicate_slides(raw_prepared, global_dedup);
                        if deduped.is_empty() {
                            return Err("去重后无有效画面页".to_string());
                        }
                        let count = deduped.len();
                        let pages: Vec<PdfSlidePage> = deduped
                            .into_iter()
                            .enumerate()
                            .map(|(pi, s)| PdfSlidePage {
                                jpeg_bytes: s.jpeg_bytes,
                                width_px: s.width_px,
                                height_px: s.height_px,
                                grayscale: s.grayscale,
                                label: format!(
                                    "P{:02} · {}",
                                    pi + 1,
                                    format_timestamp(s.timestamp_sec)
                                ),
                            })
                            .collect();
                        let chapter = PdfChapter {
                            title: doc_title.clone(),
                            pages,
                        };
                        let pdf = build_pdf_document(&doc_title, &[chapter], false)?;
                        Ok((pdf, count))
                    })
                    .await
                    .map_err(|e| format!("PDF 生成线程异常：{e}"))?;

                    match built {
                        Ok((pdf_bytes, page_count)) => {
                            let rel = ppt_relative_path(&course);
                            let full_path = output_dir.join(&rel);
                            write_bytes_atomic(&full_path, &pdf_bytes)?;
                            let now_iso = chrono::Utc::now()
                                .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
                            manifest.ppt_items.insert(
                                course.sub_id.clone(),
                                PptManifestItem {
                                    file: rel,
                                    course_title: course.course_title.clone(),
                                    course_date: course.course_date.clone(),
                                    page_count,
                                    updated_at: now_iso,
                                    source: Some("video_frame".to_string()),
                                },
                            );
                            manifest.ppt_empty_checked.remove(&course.sub_id);
                            save_manifest(&state.paths.manifest_file, &manifest)?;
                            {
                                let mut cached = state.cached_courses.write().await;
                                annotate_sessions_with_manifest(&mut cached, &manifest, &output_dir);
                                if !cached.is_empty() {
                                    let _ = state.paths.save_courses_cache(&cached);
                                }
                            }
                            completed_count += 1;
                            let size_mb = (pdf_bytes.len() as f64) / (1024.0 * 1024.0);
                            let dropped = raw_count.saturating_sub(page_count);
                            emit_log(
                                &app,
                                "success",
                                format!(
                                    "视频抽帧 PPT 完成：{label} → {page_count} 页（从 {raw_count} 帧去重 {dropped} 帧，{size_mb:.2} MB）"
                                ),
                            );
                        }
                        Err(e) => {
                            failed_count += 1;
                            let reason = format!("{label}：生成 PDF 失败（{e}）");
                            failures.push(reason.clone());
                            emit_log(&app, "error", reason);
                        }
                    }
                }
            }
            Ok(())
        }
        .await;

        state.task_running.store(false, Ordering::SeqCst);

        match run_result {
            Ok(()) => {
                let (stage, msg) = if completed_count == 0 && (failed_count > 0 || skipped_count > 0)
                {
                    let detail = failures
                        .first()
                        .cloned()
                        .unwrap_or_else(|| "未导出任何 PPT".to_string());
                    (
                        if failed_count > 0 { "error" } else { "done" },
                        if total == 1 {
                            detail
                        } else {
                            format!(
                                "PPT 导出结束：成功 0 节，跳过 {skipped_count} 节，失败 {failed_count} 节"
                            )
                        },
                    )
                } else if failed_count > 0 || skipped_count > 0 {
                    (
                        "done",
                        format!(
                            "PPT 导出完成：成功 {completed_count} 节，无抓拍跳过 {skipped_count} 节，失败 {failed_count} 节"
                        ),
                    )
                } else {
                    (
                        "done",
                        format!("PPT PDF 全部导出完成：共保存 {completed_count} 节课次"),
                    )
                };
                emit_ppt_progress(
                    &app,
                    PptProgressPayload {
                        running: false,
                        stage: stage.to_string(),
                        mode: normalized_mode,
                        item_index: total,
                        item_total: total,
                        current_title: String::new(),
                        percent: if stage == "done" { 100 } else { 0 },
                        message: msg,
                        completed_count,
                        skipped_count,
                        failed_count,
                        failures,
                    },
                );
            }
            Err(err) => {
                let cancelled = state.cancel_flag.load(Ordering::SeqCst);
                emit_ppt_progress(
                    &app,
                    PptProgressPayload {
                        running: false,
                        stage: if cancelled { "cancelled" } else { "error" }.to_string(),
                        mode: normalized_mode,
                        item_index: completed_count + skipped_count + failed_count,
                        item_total: total,
                        current_title: String::new(),
                        percent: 0,
                        message: err.clone(),
                        completed_count,
                        skipped_count,
                        failed_count,
                        failures,
                    },
                );
                emit_log(&app, if cancelled { "warn" } else { "error" }, err);
            }
        }
    });

    Ok(())
}

/// Losslessly merges already-exported single-lesson PPT PDFs of one course into
/// a single PDF with 2-level nested bookmarks (lesson chapter -> slide timestamp).
pub fn merge_course_ppt_pdfs_sync(
    output_dir: &Path,
    course_title: &str,
    items: Vec<(String, String)>, // (relative_pdf_path, chapter_label)
    target_path: &Path,
) -> Result<MergePdfResult, String> {
    if items.is_empty() {
        return Err("没有可合并的已导出 PPT PDF".to_string());
    }
    let mut chapters: Vec<PdfChapter> = Vec::with_capacity(items.len());
    let mut total_pages = 0usize;

    for (rel_path, chapter_label) in items {
        let safe_path = resolve_safe_relative_pdf(output_dir, &rel_path)?;
        let bytes = fs::read(&safe_path)
            .map_err(|e| format!("读取单节 PDF ({rel_path}) 失败：{e}"))?;
        let pages = extract_slides_from_generated_pdf(&bytes)?;
        let n = pages.len();
        total_pages += n;
        chapters.push(PdfChapter {
            title: format!("{chapter_label} ({n} 页)"),
            pages,
        });
    }

    let doc_title = format!("{course_title} · 课堂 PPT 合集（共 {} 节）", chapters.len());
    let merged_bytes = build_pdf_document(&doc_title, &chapters, true)?;
    write_bytes_atomic(target_path, &merged_bytes)?;

    Ok(MergePdfResult {
        output_path: target_path.to_string_lossy().to_string(),
        session_count: chapters.len(),
        page_count: total_pages,
        size_bytes: merged_bytes.len() as u64,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgb, RgbImage};

    fn make_jpeg(w: u32, h: u32, fill: [u8; 3], stripe_y: Option<u32>) -> Vec<u8> {
        let mut img = RgbImage::from_pixel(w, h, Rgb(fill));
        if let Some(sy) = stripe_y {
            for y in sy..(sy + 24).min(h) {
                for x in 0..w {
                    img.put_pixel(x, y, Rgb([20, 40, 210]));
                }
            }
        }
        let mut out = Vec::new();
        let mut enc = JpegEncoder::new_with_quality(Cursor::new(&mut out), 90);
        enc.encode_image(&img).unwrap();
        out
    }

    #[test]
    fn inspects_baseline_jpeg_and_preserves_bytes_losslessly() {
        let raw = make_jpeg(160, 90, [245, 245, 245], Some(20));
        let info = inspect_jpeg_header(&raw).expect("valid jpeg");
        assert_eq!(info.width, 160);
        assert_eq!(info.height, 90);
        assert_eq!(info.components, 3);
        assert!(info.is_baseline_sequential);

        let prepared = prepare_slide_image(raw.clone(), Some(75.0), None).unwrap();
        assert_eq!(prepared.jpeg_bytes, raw); // 100% untouched byte passthrough
        assert!(!prepared.grayscale);
    }

    #[test]
    fn deduplicates_adjacent_keeping_latest_frame_and_supports_global_dedup() {
        let j_a1 = make_jpeg(160, 90, [250, 250, 250], Some(10));
        // Tiny 2-pixel brightness jitter -> should be considered duplicate of A1
        let mut img_a2 = image::load_from_memory(&j_a1).unwrap().to_rgb8();
        img_a2.put_pixel(5, 5, Rgb([200, 200, 200]));
        let mut j_a2 = Vec::new();
        JpegEncoder::new_with_quality(Cursor::new(&mut j_a2), 90)
            .encode_image(&img_a2)
            .unwrap();

        let j_b = make_jpeg(160, 90, [250, 250, 250], Some(55));
        let j_a_revisit = j_a1.clone();

        let slides = vec![
            prepare_slide_image(j_a1.clone(), Some(10.0), None).unwrap(),
            prepare_slide_image(j_a2.clone(), Some(25.0), None).unwrap(),
            prepare_slide_image(j_b.clone(), Some(60.0), None).unwrap(),
            prepare_slide_image(j_a_revisit, Some(120.0), None).unwrap(),
        ];

        // Adjacent dedup: A1+A2 collapse into 1 (keeping A2 bytes + A1 timestamp 10.0), B kept, revisit A kept
        let adj = deduplicate_slides(slides.clone(), false);
        assert_eq!(adj.len(), 3);
        assert_eq!(adj[0].timestamp_sec, Some(10.0));
        assert_eq!(adj[0].jpeg_bytes, j_a2);
        assert_eq!(adj[1].timestamp_sec, Some(60.0));
        assert_eq!(adj[2].timestamp_sec, Some(120.0));

        // Global dedup: revisit A is dropped as well
        let glob = deduplicate_slides(slides, true);
        assert_eq!(glob.len(), 2);
        assert_eq!(glob[0].timestamp_sec, Some(10.0));
        assert_eq!(glob[1].timestamp_sec, Some(60.0));
    }

    #[test]
    fn builds_valid_pdf_with_bookmarks_and_merges_losslessly() {
        let j1 = make_jpeg(320, 180, [255, 255, 255], Some(20));
        let j2 = make_jpeg(320, 180, [240, 248, 255], Some(90));
        let j3 = make_jpeg(320, 180, [255, 245, 238], Some(130));

        let ch1 = PdfChapter {
            title: "数字图像处理 2026-09-22".to_string(),
            pages: vec![
                PdfSlidePage {
                    jpeg_bytes: j1.clone(),
                    width_px: 320,
                    height_px: 180,
                    grayscale: false,
                    label: "P01 · 00:01:15".to_string(),
                },
                PdfSlidePage {
                    jpeg_bytes: j2.clone(),
                    width_px: 320,
                    height_px: 180,
                    grayscale: false,
                    label: "P02 · 00:05:40".to_string(),
                },
            ],
        };
        let pdf1 = build_pdf_document("第1节", &[ch1], false).unwrap();
        assert!(pdf1.starts_with(b"%PDF-1.4\n"));
        assert!(pdf1.ends_with(b"%%EOF\n"));

        let extracted1 = extract_slides_from_generated_pdf(&pdf1).unwrap();
        assert_eq!(extracted1.len(), 2);
        assert_eq!(extracted1[0].jpeg_bytes, j1);
        assert_eq!(extracted1[1].jpeg_bytes, j2);
        assert_eq!(extracted1[0].label, "P01 · 00:01:15");
        assert_eq!(extracted1[1].label, "P02 · 00:05:40");

        let ch2 = PdfChapter {
            title: "数字图像处理 2026-09-24".to_string(),
            pages: vec![PdfSlidePage {
                jpeg_bytes: j3.clone(),
                width_px: 320,
                height_px: 180,
                grayscale: false,
                label: "P01 · 00:00:30".to_string(),
            }],
        };
        let pdf2 = build_pdf_document("第2节", &[ch2], false).unwrap();

        let dir = tempfile::tempdir().unwrap();
        let p_dir = dir.path().join("数字图像处理").join("ppt");
        fs::create_dir_all(&p_dir).unwrap();
        fs::write(p_dir.join("s1.pdf"), &pdf1).unwrap();
        fs::write(p_dir.join("s2.pdf"), &pdf2).unwrap();

        let merged_out = p_dir.join("merged.pdf");
        let res = merge_course_ppt_pdfs_sync(
            dir.path(),
            "数字图像处理",
            vec![
                ("数字图像处理/ppt/s1.pdf".to_string(), "2026-09-22 第7-8节".to_string()),
                ("数字图像处理/ppt/s2.pdf".to_string(), "2026-09-24 第5-6节".to_string()),
            ],
            &merged_out,
        )
        .unwrap();
        assert_eq!(res.session_count, 2);
        assert_eq!(res.page_count, 3);
        let merged_bytes = fs::read(&merged_out).unwrap();
        let merged_pages = extract_slides_from_generated_pdf(&merged_bytes).unwrap();
        assert_eq!(merged_pages.len(), 3);
        assert_eq!(merged_pages[0].jpeg_bytes, j1);
        assert_eq!(merged_pages[1].jpeg_bytes, j2);
        assert_eq!(merged_pages[2].jpeg_bytes, j3);
        assert_eq!(merged_pages[2].label, "P01 · 00:00:30");
    }

    #[test]
    fn normalizes_epoch_and_relative_slide_timestamps() {
        let rel = normalize_slide_timestamps(&[Some(0.0), Some(125.0), None], None);
        assert_eq!(rel, vec![Some(0.0), Some(125.0), None]);

        let epoch = normalize_slide_timestamps(
            &[Some(1_790_000_060.0), Some(1_790_000_300.0)],
            Some(1_790_000_000.0),
        );
        assert_eq!(epoch, vec![Some(60.0), Some(300.0)]);
    }
}
