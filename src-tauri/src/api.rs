use crate::models::{today_shanghai, CourseSession};
use regex::Regex;
use reqwest::header::{HeaderMap, HeaderValue, ACCEPT, AUTHORIZATION, COOKIE, REFERER, USER_AGENT};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::OnceLock;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use url::Url;

pub const BROWSER_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36 Edg/131.0.0.0";

static UUID_SEQ: AtomicU64 = AtomicU64::new(1);
static LAST_SIGN_SEC: AtomicU64 = AtomicU64::new(0);

/// Returns a strictly monotonic Unix timestamp (seconds) so back-to-back OPEN_PLAY_AUTH
/// requests never collide on the same `t=` token (SCUT's `rump` proxy rejects same-second
/// reuse with HTTP 403 Forbidden).
pub fn next_play_auth_timestamp() -> u64 {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    loop {
        let prev = LAST_SIGN_SEC.load(Ordering::SeqCst);
        let next = if now > prev { now } else { prev + 1 };
        if LAST_SIGN_SEC
            .compare_exchange(prev, next, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok()
        {
            return next;
        }
    }
}

/// Standard RFC 1321 MD5 lowercase hex digest (used by SCUT's OPEN_PLAY_AUTH `t=` signature).
pub fn md5_hex(input: &[u8]) -> String {
    const K: [u32; 64] = [
        0xd76aa478, 0xe8c7b756, 0x242070db, 0xc1bdceee, 0xf57c0faf, 0x4787c62a, 0xa8304613,
        0xfd469501, 0x698098d8, 0x8b44f7af, 0xffff5bb1, 0x895cd7be, 0x6b901122, 0xfd987193,
        0xa679438e, 0x49b40821, 0xf61e2562, 0xc040b340, 0x265e5a51, 0xe9b6c7aa, 0xd62f105d,
        0x02441453, 0xd8a1e681, 0xe7d3fbc8, 0x21e1cde6, 0xc33707d6, 0xf4d50d87, 0x455a14ed,
        0xa9e3e905, 0xfcefa3f8, 0x676f02d9, 0x8d2a4c8a, 0xfffa3942, 0x8771f681, 0x6d9d6122,
        0xfde5380c, 0xa4beea44, 0x4bdecfa9, 0xf6bb4b60, 0xbebfbc70, 0x289b7ec6, 0xeaa127fa,
        0xd4ef3085, 0x04881d05, 0xd9d4d039, 0xe6db99e5, 0x1fa27cf8, 0xc4ac5665, 0xf4292244,
        0x432aff97, 0xab9423a7, 0xfc93a039, 0x655b59c3, 0x8f0ccc92, 0xffeff47d, 0x85845dd1,
        0x6fa87e4f, 0xfe2ce6e0, 0xa3014314, 0x4e0811a1, 0xf7537e82, 0xbd3af235, 0x2ad7d2bb,
        0xeb86d391,
    ];
    const S: [u32; 64] = [
        7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 5, 9, 14, 20, 5, 9, 14, 20, 5,
        9, 14, 20, 5, 9, 14, 20, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 6, 10,
        15, 21, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21,
    ];

    let mut msg = input.to_vec();
    let bit_len = (input.len() as u64).wrapping_mul(8);
    msg.push(0x80);
    while (msg.len() % 64) != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_le_bytes());

    let (mut a0, mut b0, mut c0, mut d0): (u32, u32, u32, u32) =
        (0x67452301, 0xefcdab89, 0x98badcfe, 0x10325476);

    for chunk in msg.chunks_exact(64) {
        let mut m = [0u32; 16];
        for (i, w) in chunk.chunks_exact(4).enumerate() {
            m[i] = u32::from_le_bytes([w[0], w[1], w[2], w[3]]);
        }
        let (mut a, mut b, mut c, mut d) = (a0, b0, c0, d0);
        for i in 0..64 {
            let (f, g) = match i {
                0..=15 => ((b & c) | ((!b) & d), i),
                16..=31 => ((d & b) | ((!d) & c), (5 * i + 1) % 16),
                32..=47 => (b ^ c ^ d, (3 * i + 5) % 16),
                _ => (c ^ (b | (!d)), (7 * i) % 16),
            };
            let tmp = d;
            d = c;
            c = b;
            let sum = a
                .wrapping_add(f)
                .wrapping_add(K[i])
                .wrapping_add(m[g]);
            b = b.wrapping_add(sum.rotate_left(S[i]));
            a = tmp;
        }
        a0 = a0.wrapping_add(a);
        b0 = b0.wrapping_add(b);
        c0 = c0.wrapping_add(c);
        d0 = d0.wrapping_add(d);
    }

    let mut out = String::with_capacity(32);
    for word in [a0, b0, c0, d0] {
        for byte in word.to_le_bytes() {
            out.push_str(&format!("{byte:02x}"));
        }
    }
    out
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(hi), Some(lo)) = (
                (bytes[i + 1] as char).to_digit(16),
                (bytes[i + 2] as char).to_digit(16),
            ) {
                out.push(((hi << 4) | lo) as u8);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

/// Mirrors SCUT's `$util.getToken()`: parses the `_token` cookie value
/// (PHP-serialized `{i:0;s:6:"_token";i:1;s:N:"<jwt>";}`) for `Authorization: Bearer`.
pub fn extract_bearer_token_from_cookie(cookie_header: &str) -> Option<String> {
    static TOKEN_RE: OnceLock<Regex> = OnceLock::new();
    let re = TOKEN_RE.get_or_init(|| {
        Regex::new(r#"\{i:\d+;s:\d+:"_token";i:\d+;s:\d+:"([^"]+)";\}"#).unwrap()
    });
    for part in cookie_header.split(';') {
        let trimmed = part.trim();
        if let Some(raw_val) = trimmed.strip_prefix("_token=") {
            let decoded = percent_decode(raw_val);
            if let Some(caps) = re.captures(&decoded) {
                if let Some(m) = caps.get(1) {
                    let tok = m.as_str().trim();
                    if !tok.is_empty() {
                        return Some(tok.to_string());
                    }
                }
            }
        }
    }
    None
}

#[derive(Debug, Clone)]
pub struct PlayAuthUser {
    pub id: String,
    pub tenant_id: String,
    pub account: String,
}

pub fn sign_play_auth_url(
    url: &str,
    user: &PlayAuthUser,
    unix_secs: u64,
) -> String {
    let with_uuid = append_client_uuid(url);
    let Ok(parsed) = Url::parse(&with_uuid) else {
        return with_uuid;
    };
    let pathname = parsed.path();
    let rev_account: String = user.account.chars().rev().collect();
    let preimage = format!(
        "{pathname}{}{}{rev_account}{unix_secs}",
        user.id, user.tenant_id
    );
    let sig = md5_hex(preimage.as_bytes());
    let sep = if with_uuid.contains('?') { '&' } else { '?' };
    format!("{with_uuid}{sep}t={}-{unix_secs}-{sig}", user.id)
}

pub async fn get_play_auth_user(
    client: &reqwest::Client,
    base_url: &str,
    cookie_header: &str,
) -> Option<PlayAuthUser> {
    let bearer = extract_bearer_token_from_cookie(cookie_header);
    for attempt in 0..2 {
        if attempt > 0 {
            tokio::time::sleep(Duration::from_millis(450)).await;
        }
        for path in ["/userapi/v1/infosimple", "/courseapi/userapi/v1/infosimple"] {
            let url = format!("{}{}", base_url.trim_end_matches('/'), path);
            let mut headers = HeaderMap::new();
            headers.insert(USER_AGENT, HeaderValue::from_static(BROWSER_UA));
            headers.insert(
                ACCEPT,
                HeaderValue::from_static("application/json, text/plain, */*"),
            );
            if let Ok(val) = HeaderValue::from_str(&format!("{}/", base_url.trim_end_matches('/'))) {
                headers.insert(REFERER, val);
            }
            if !cookie_header.is_empty() {
                if let Ok(val) = HeaderValue::from_str(cookie_header) {
                    headers.insert(COOKIE, val);
                }
            }
            if let Some(ref tok) = bearer {
                if let Ok(val) = HeaderValue::from_str(&format!("Bearer {tok}")) {
                    headers.insert(AUTHORIZATION, val);
                }
            }
            let Ok(resp) = client.get(&url).headers(headers).send().await else {
                continue;
            };
            if !resp.status().is_success() {
                continue;
            }
            let Ok(body) = resp.json::<Value>().await else {
                continue;
            };
            let params = body
                .get("params")
                .or_else(|| body.get("data"))
                .unwrap_or(&body);
            let id = params.get("id").and_then(value_to_string);
            let tenant_id = params
                .get("tenant_id")
                .or_else(|| params.get("tenant").and_then(|t| t.get("id")))
                .and_then(value_to_string);
            let account = params
                .get("account")
                .or_else(|| params.get("username"))
                .and_then(value_to_string);
            if let (Some(id), Some(tenant_id), Some(account)) = (id, tenant_id, account) {
                return Some(PlayAuthUser {
                    id,
                    tenant_id,
                    account,
                });
            }
        }
    }
    None
}

pub fn generate_client_uuid() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let seq = UUID_SEQ.fetch_add(1, Ordering::Relaxed);
    let mut hasher = Sha256::new();
    hasher.update(nanos.to_le_bytes());
    hasher.update(seq.to_le_bytes());
    hasher.update(std::process::id().to_le_bytes());
    let d = hasher.finalize();
    format!(
        "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        d[0], d[1], d[2], d[3],
        d[4], d[5],
        (d[6] & 0x0f) | 0x40, d[7],
        (d[8] & 0x3f) | 0x80, d[9],
        d[10], d[11], d[12], d[13], d[14], d[15]
    )
}

/// Mirrors SCUT web player's `$util.concatUUID(url)`: without `clientUUID`, the
/// platform media proxy (`Server: rump`) returns HTTP 500 Internal Server Error.
pub fn append_client_uuid(url: &str) -> String {
    let trimmed = url.trim();
    if trimmed.is_empty() || trimmed.contains("clientUUID=") {
        return trimmed.to_string();
    }
    let sep = if trimmed.contains('?') { '&' } else { '?' };
    format!("{trimmed}{sep}clientUUID={}", generate_client_uuid())
}

#[derive(Debug, Clone)]
pub struct ReplayStreamInfo {
    pub url: String,
    pub needs_credentials: bool,
    pub sub_title: Option<String>,
    pub start_sec: Option<f64>,
}

#[derive(Debug, Clone)]
pub enum ApiError {
    AuthRequired(String),
    Network(String),
    InvalidResponse(String),
}

impl std::fmt::Display for ApiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ApiError::AuthRequired(m) => write!(f, "{m}"),
            ApiError::Network(m) => write!(f, "{m}"),
            ApiError::InvalidResponse(m) => write!(f, "{m}"),
        }
    }
}

fn auth_text_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)登录|login|认证").unwrap())
}

pub fn build_http_client(base_url: &str) -> Result<reqwest::Client, String> {
    let allowed_host = Url::parse(base_url)
        .ok()
        .and_then(|u| u.host_str().map(|h| h.to_lowercase()));

    let policy = reqwest::redirect::Policy::custom(move |attempt| {
        if attempt.previous().len() >= 5 {
            return attempt.stop();
        }
        let next_host = attempt.url().host_str().map(|h| h.to_lowercase());
        if next_host == allowed_host {
            attempt.follow()
        } else {
            // Cross-host redirect (e.g. to sso.scut.edu.cn) indicates session expired
            attempt.stop()
        }
    });

    reqwest::Client::builder()
        .redirect(policy)
        .connect_timeout(Duration::from_secs(12))
        .timeout(Duration::from_secs(25))
        .build()
        .map_err(|e| format!("初始化 HTTP 客户端失败：{e}"))
}

fn code_is_unauth(v: Option<&Value>) -> bool {
    match v {
        Some(Value::Number(n)) => matches!(n.as_i64(), Some(401) | Some(403)),
        Some(Value::String(s)) => matches!(s.trim(), "401" | "403"),
        _ => false,
    }
}

fn looks_unauthenticated(status: u16, body: Option<&Value>, raw_text: &str) -> bool {
    if matches!(status, 301 | 302 | 303 | 307 | 308 | 401 | 403) {
        return true;
    }
    if let Some(val) = body {
        if let Some(s) = val.as_str() {
            if auth_text_regex().is_match(s) {
                return true;
            }
        }
        if code_is_unauth(val.get("code")) {
            return true;
        }
        if let Some(msg) = val
            .get("msg")
            .or_else(|| val.get("message"))
            .and_then(|v| v.as_str())
        {
            if (val.get("code").and_then(|c| c.as_i64()).unwrap_or(0) != 0)
                && auth_text_regex().is_match(msg)
            {
                return true;
            }
        }
    } else if auth_text_regex().is_match(raw_text) {
        return true;
    }
    false
}

pub async fn request_json(
    client: &reqwest::Client,
    base_url: &str,
    cookie_header: &str,
    path: &str,
    params: &[(&str, &str)],
) -> Result<Value, ApiError> {
    let mut url = Url::parse(base_url)
        .and_then(|base| base.join(path))
        .map_err(|e| ApiError::InvalidResponse(format!("无效接口地址：{e}")))?;

    {
        let mut pairs = url.query_pairs_mut();
        for (k, v) in params {
            if !v.is_empty() {
                pairs.append_pair(k, v);
            }
        }
    }

    let mut headers = HeaderMap::new();
    headers.insert(ACCEPT, HeaderValue::from_static("application/json, text/plain, */*"));
    headers.insert(USER_AGENT, HeaderValue::from_static(BROWSER_UA));
    if let Ok(referer) = HeaderValue::from_str(&format!("{}/", base_url.trim_end_matches('/'))) {
        headers.insert(REFERER, referer);
    }
    if !cookie_header.is_empty() {
        let cookie_val = HeaderValue::from_str(cookie_header)
            .map_err(|_| ApiError::AuthRequired("Cookie 头部格式无效，请重新登录。".to_string()))?;
        headers.insert(COOKIE, cookie_val);
        if let Some(tok) = extract_bearer_token_from_cookie(cookie_header) {
            if let Ok(auth_val) = HeaderValue::from_str(&format!("Bearer {tok}")) {
                headers.insert(AUTHORIZATION, auth_val);
            }
        }
    }

    let response = client
        .get(url)
        .headers(headers)
        .send()
        .await
        .map_err(|e| ApiError::Network(format!("请求课程平台失败：{e}")))?;

    let status = response.status().as_u16();
    if matches!(status, 301 | 302 | 303 | 307 | 308 | 401 | 403) {
        return Err(ApiError::AuthRequired("课程网站登录态已失效。".to_string()));
    }

    let text = response
        .text()
        .await
        .map_err(|e| ApiError::Network(format!("读取平台响应失败：{e}")))?;
    let parsed = serde_json::from_str::<Value>(&text).ok();
    let preview: String = text.chars().take(2000).collect();

    if looks_unauthenticated(status, parsed.as_ref(), &preview) {
        return Err(ApiError::AuthRequired("课程网站登录态已失效。".to_string()));
    }

    parsed.ok_or_else(|| ApiError::InvalidResponse(format!("接口返回的不是 JSON：{path}")))
}

fn value_to_string(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_string())
            }
        }
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

fn course_start_seconds(context: &Map<String, Value>) -> Option<f64> {
    let raw = context
        .get("start_at")
        .or_else(|| context.get("startAt"))
        .or_else(|| context.get("course_begin"))?;
    let num = match raw {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().parse::<f64>().ok(),
        _ => None,
    }?;
    if !num.is_finite() {
        return None;
    }
    Some(if num > 100_000_000_000.0 {
        num / 1000.0
    } else {
        num
    })
}

pub fn flatten_course_data(body: &Value, requested_date: &str) -> Vec<CourseSession> {
    let root = body
        .get("data")
        .or_else(|| body.get("result"))
        .unwrap_or(body);
    let groups = root
        .get("list")
        .or_else(|| root.get("data"))
        .unwrap_or(root);

    let mut result: Vec<CourseSession> = Vec::new();

    fn visit(
        value: &Value,
        inherited: &Map<String, Value>,
        requested_date: &str,
        out: &mut Vec<CourseSession>,
    ) {
        match value {
            Value::Array(items) => {
                for item in items {
                    visit(item, inherited, requested_date, out);
                }
            }
            Value::Object(map) => {
                let mut context = inherited.clone();
                for (k, v) in map {
                    context.insert(k.clone(), v.clone());
                }

                let nested = map
                    .get("list")
                    .or_else(|| map.get("sub_list"))
                    .or_else(|| map.get("subs"))
                    .or_else(|| map.get("course"))
                    .or_else(|| map.get("children"));

                if let Some(n) = nested {
                    visit(n, &context, requested_date, out);
                }

                let id_val = map
                    .get("sub_id")
                    .or_else(|| map.get("subId"))
                    .or_else(|| map.get("sub"))
                    .or_else(|| map.get("subject_id"));

                if nested.is_none() && id_val.is_none() {
                    for child in map.values() {
                        visit(child, inherited, requested_date, out);
                    }
                }

                if let Some(id) = id_val.and_then(value_to_string) {
                    let course_title = map
                        .get("course_title")
                        .and_then(value_to_string)
                        .or_else(|| map.get("courseTitle").and_then(value_to_string))
                        .or_else(|| context.get("title").and_then(value_to_string))
                        .or_else(|| context.get("course_name").and_then(value_to_string))
                        .unwrap_or_else(|| "未命名课程".to_string());

                    let sub_title = map
                        .get("sub_title")
                        .and_then(value_to_string)
                        .or_else(|| map.get("subTitle").and_then(value_to_string))
                        .or_else(|| map.get("title").and_then(value_to_string))
                        .unwrap_or_default();

                    let sub_status = map
                        .get("sub_status")
                        .and_then(value_to_string)
                        .or_else(|| map.get("subStatus").and_then(value_to_string))
                        .or_else(|| map.get("status").and_then(value_to_string))
                        .unwrap_or_default();

                    let course_id = map
                        .get("course_id")
                        .and_then(value_to_string)
                        .or_else(|| map.get("courseId").and_then(value_to_string))
                        .or_else(|| map.get("course").and_then(value_to_string))
                        .or_else(|| context.get("course_id").and_then(value_to_string))
                        .or_else(|| context.get("courseId").and_then(value_to_string))
                        .or_else(|| context.get("course").and_then(value_to_string));

                    out.push(CourseSession {
                        sub_id: id,
                        course_id,
                        course_title,
                        sub_title,
                        course_date: requested_date.to_string(),
                        sub_status,
                        start_sec: course_start_seconds(&context),
                        export_status: "pending".to_string(),
                        exported_file: None,
                        exported_at: None,
                        source: None,
                        ppt_status: "none".to_string(),
                        ppt_file: None,
                        ppt_page_count: None,
                        ppt_exported_at: None,
                    });
                }
            }
            _ => {}
        }
    }

    visit(groups, &Map::new(), requested_date, &mut result);

    let mut unique: HashMap<String, CourseSession> = HashMap::new();
    let mut order: Vec<String> = Vec::new();
    for item in result {
        if !unique.contains_key(&item.sub_id) {
            order.push(item.sub_id.clone());
        }
        unique.insert(item.sub_id.clone(), item);
    }

    order
        .into_iter()
        .filter_map(|id| unique.remove(&id))
        .collect()
}

pub async fn list_courses(
    client: &reqwest::Client,
    base_url: &str,
    cookie_header: &str,
    date: &str,
) -> Result<Vec<CourseSession>, ApiError> {
    let body = request_json(
        client,
        base_url,
        cookie_header,
        "/courseapi/v2/course-live/get-my-course-day",
        &[("day", date)],
    )
    .await?;
    Ok(flatten_course_data(&body, date))
}

pub async fn get_transcription(
    client: &reqwest::Client,
    base_url: &str,
    cookie_header: &str,
    sub_id: &str,
) -> Result<Value, ApiError> {
    request_json(
        client,
        base_url,
        cookie_header,
        "/courseapi/v3/web-socket/search-trans-result",
        &[("sub_id", sub_id), ("format", "json")],
    )
    .await
}

pub async fn probe_auth(
    client: &reqwest::Client,
    base_url: &str,
    cookie_header: &str,
) -> Result<(), ApiError> {
    if cookie_header.trim().is_empty() {
        return Err(ApiError::AuthRequired("未检测到登录 Cookie。".to_string()));
    }
    let today = today_shanghai();
    let _ = request_json(
        client,
        base_url,
        cookie_header,
        "/courseapi/v2/course-live/get-my-course-day",
        &[("day", &today)],
    )
    .await?;
    Ok(())
}

fn quality_priority(label: &str) -> i32 {
    let lower = label.to_lowercase();
    if lower.contains("audio") || lower.contains("音频") {
        0
    } else if lower.contains("360") || lower.contains("流畅") || lower.contains("普清") {
        1
    } else if lower.contains("480") || lower.contains("标清") || lower.contains("sd") {
        2
    } else if lower.contains("720") || lower.contains("高清") || lower.contains("hd") {
        3
    } else if lower.contains("1080") || lower.contains("超清") || lower.contains("原画") {
        4
    } else {
        5
    }
}

fn looks_like_media_url(value: &str) -> bool {
    let trimmed = value.trim();
    trimmed.starts_with("http://") || trimmed.starts_with("https://")
}

fn extract_candidate_urls_from_payload(
    body: &Value,
) -> (Vec<String>, bool, Option<String>, Option<f64>) {
    extract_candidate_urls_with_mode(body, false)
}

fn extract_candidate_urls_with_mode(
    body: &Value,
    prefer_high_quality: bool,
) -> (Vec<String>, bool, Option<String>, Option<f64>) {
    let root = body
        .get("data")
        .or_else(|| body.get("result"))
        .unwrap_or(body);
    let item = root
        .get("list")
        .and_then(|v| v.as_array())
        .and_then(|arr| arr.first())
        .or_else(|| {
            body.get("list")
                .and_then(|v| v.as_array())
                .and_then(|arr| arr.first())
        })
        .unwrap_or(root);

    let sub_title = item
        .get("sub_title")
        .or_else(|| item.get("subTitle"))
        .and_then(value_to_string);
    let start_sec = item.as_object().and_then(course_start_seconds);

    let content = item.get("content").unwrap_or(item);
    let save_playback = content
        .get("save_playback")
        .or_else(|| item.get("save_playback"));

    let needs_credentials = save_playback
        .and_then(|sp| sp.get("is_m3u8"))
        .or_else(|| item.get("is_m3u8"))
        .and_then(|v| v.as_str())
        .map(|s| s.eq_ignore_ascii_case("yes") || s == "1")
        .unwrap_or(false);

    let mut urls: Vec<String> = Vec::new();
    let mut push_unique = |raw: &str| {
        let trimmed = raw.trim();
        if looks_like_media_url(trimmed) && !urls.iter().any(|u| u == trimmed) {
            urls.push(trimmed.to_string());
        }
    };

    // 1. Prefer lowest-bitrate stream from play_addres_arr (fastest audio extraction)
    if let Some(arr_obj) = save_playback
        .and_then(|sp| sp.get("play_addres_arr"))
        .and_then(|v| v.as_object())
    {
        let mut candidates: Vec<(i32, String)> = arr_obj
            .iter()
            .filter_map(|(k, v)| {
                let url = v.as_str()?.trim();
                if looks_like_media_url(url) {
                    Some((quality_priority(k), url.to_string()))
                } else {
                    None
                }
            })
            .collect();
        if prefer_high_quality {
            // Highest resolution first for crisp PPT frame extraction (skip pure audio)
            candidates.retain(|(prio, _)| *prio > 0);
            candidates.sort_by_key(|(prio, _)| -(*prio));
        } else {
            candidates.sort_by_key(|(prio, _)| *prio);
        }
        for (_, url) in candidates {
            push_unique(&url);
        }
    }

    // 2. Direct save_playback fields: contents / mpc / pgc
    if let Some(sp) = save_playback {
        for key in ["contents", "mpc", "pgc", "url", "m3u8", "mp4"] {
            if let Some(url) = sp.get(key).and_then(|v| v.as_str()) {
                push_unique(url);
            }
        }
    }

    // 3. video_list fallback
    if let Some(vlist) = item.get("video_list").and_then(|v| v.as_array()) {
        for v in vlist {
            for key in ["preview_url", "play_url", "url"] {
                if let Some(url) = v.get(key).and_then(|x| x.as_str()) {
                    push_unique(url);
                }
            }
        }
    }

    // 4. Isolation API formatUrlMap structure (`data["3"]["formatUrlMap"][0]`)
    if let Some(map) = root.as_object() {
        for key in ["3", "4", "1", "2"] {
            if let Some(arr) = map
                .get(key)
                .and_then(|v| v.get("formatUrlMap"))
                .and_then(|v| v.as_array())
            {
                for entry in arr {
                    if let Some(url) = entry.as_str() {
                        push_unique(url);
                    }
                }
            }
        }
    }

    // 5. Top-level direct stream fields fallback
    for key in ["play_url", "replay_url", "video_url", "m3u8_url", "mp4_url"] {
        if let Some(url) = item.get(key).and_then(|v| v.as_str()) {
            push_unique(url);
        }
    }

    (urls, needs_credentials, sub_title, start_sec)
}

pub fn extract_replay_from_payload(body: &Value) -> Option<ReplayStreamInfo> {
    let (urls, needs_credentials, sub_title, start_sec) = extract_candidate_urls_from_payload(body);
    let first = urls.into_iter().next()?;
    Some(ReplayStreamInfo {
        url: first,
        needs_credentials,
        sub_title,
        start_sec,
    })
}

pub async fn get_replay_stream(
    client: &reqwest::Client,
    base_url: &str,
    cookie_header: &str,
    sub_id: &str,
    course_id: Option<&str>,
    cached_user: Option<&PlayAuthUser>,
) -> Result<(ReplayStreamInfo, Option<PlayAuthUser>), ApiError> {
    get_replay_stream_with_mode(client, base_url, cookie_header, sub_id, course_id, cached_user, false).await
}

pub async fn get_replay_stream_for_video_ppt(
    client: &reqwest::Client,
    base_url: &str,
    cookie_header: &str,
    sub_id: &str,
    course_id: Option<&str>,
    cached_user: Option<&PlayAuthUser>,
) -> Result<(ReplayStreamInfo, Option<PlayAuthUser>), ApiError> {
    get_replay_stream_with_mode(client, base_url, cookie_header, sub_id, course_id, cached_user, true).await
}

async fn get_replay_stream_with_mode(
    client: &reqwest::Client,
    base_url: &str,
    cookie_header: &str,
    sub_id: &str,
    course_id: Option<&str>,
    cached_user: Option<&PlayAuthUser>,
    prefer_high_quality: bool,
) -> Result<(ReplayStreamInfo, Option<PlayAuthUser>), ApiError> {
    let mut all_urls: Vec<String> = Vec::new();
    let mut needs_credentials = false;
    let mut sub_title: Option<String> = None;
    let mut start_sec: Option<f64> = None;
    let mut needs_isolation = false;

    fn merge_body(
        body: &Value,
        prefer_high_quality: bool,
        all_urls: &mut Vec<String>,
        needs_credentials: &mut bool,
        sub_title: &mut Option<String>,
        start_sec: &mut Option<f64>,
        needs_isolation: &mut bool,
    ) {
        let root = body
            .get("data")
            .or_else(|| body.get("result"))
            .unwrap_or(body);
        let item = root
            .get("list")
            .and_then(|v| v.as_array())
            .and_then(|arr| arr.first())
            .or_else(|| {
                body.get("list")
                    .and_then(|v| v.as_array())
                    .and_then(|arr| arr.first())
            })
            .unwrap_or(root);
        let pub_val = item.get("publish").and_then(value_to_string);
        let show_val = item.get("show").and_then(value_to_string);
        if pub_val.as_deref() == Some("2") || show_val.as_deref() == Some("no") {
            *needs_isolation = true;
        }

        let (urls, cred, st, sec) = extract_candidate_urls_with_mode(body, prefer_high_quality);
        if cred {
            *needs_credentials = true;
        }
        if sub_title.is_none() {
            *sub_title = st;
        }
        if start_sec.is_none() {
            *start_sec = sec;
        }
        for u in urls {
            if !all_urls.iter().any(|x| x == &u) {
                all_urls.push(u);
            }
        }
    }

    let mut params: Vec<(&str, &str)> = vec![
        ("all", "1"),
        ("sub_id", sub_id),
        ("with_sub_data", "1"),
        ("with_room_data", "1"),
        ("show_all", "1"),
        ("show_delete", "2"),
    ];
    if let Some(cid) = course_id.filter(|s| !s.trim().is_empty()) {
        params.push(("course_id", cid));
    }

    match request_json(
        client,
        base_url,
        cookie_header,
        "/courseapi/v2/course-live/search-live-course-list",
        &params,
    )
    .await
    {
        Ok(body) => merge_body(
            &body,
            prefer_high_quality,
            &mut all_urls,
            &mut needs_credentials,
            &mut sub_title,
            &mut start_sec,
            &mut needs_isolation,
        ),
        Err(ApiError::AuthRequired(m)) => return Err(ApiError::AuthRequired(m)),
        Err(_) => {}
    }

    if all_urls.is_empty() {
        let mut sub_params: Vec<(&str, &str)> = vec![("sub_id", sub_id)];
        if let Some(cid) = course_id.filter(|s| !s.trim().is_empty()) {
            sub_params.push(("course_id", cid));
        }
        match request_json(
            client,
            base_url,
            cookie_header,
            "/courseapi/v3/portal-home-setting/get-sub-info",
            &sub_params,
        )
        .await
        {
            Ok(body) => merge_body(
                &body,
                prefer_high_quality,
                &mut all_urls,
                &mut needs_credentials,
                &mut sub_title,
                &mut start_sec,
                &mut needs_isolation,
            ),
            Err(ApiError::AuthRequired(m)) => return Err(ApiError::AuthRequired(m)),
            Err(_) => {}
        }
    }

    // Isolated/non-public courses supply playback streams via get-sub-isolation-url
    if all_urls.is_empty() || needs_isolation {
        if let Ok(iso_body) = request_json(
            client,
            base_url,
            cookie_header,
            "/courseapi/v3/portal-home-setting/get-sub-isolation-url",
            &[("sub_id", sub_id)],
        )
        .await
        {
            let (iso_urls, _, _, _) =
                extract_candidate_urls_with_mode(&iso_body, prefer_high_quality);
            for u in iso_urls {
                if !all_urls.iter().any(|x| x == &u) {
                    if needs_isolation {
                        all_urls.insert(0, u);
                    } else {
                        all_urls.push(u);
                    }
                }
            }
        }
    }

    let Some(chosen_raw) = all_urls.into_iter().next() else {
        return Err(ApiError::InvalidResponse(
            "该课次在百步梯学堂上没有可播放的回放视频流，无法提取音频。".to_string(),
        ));
    };

    // IMPORTANT: SCUT's media proxy (`Server: rump`) binds/consumes each signed
    // `t=` token per Unix second. Do NOT pre-probe the URL before ffmpeg; use a
    // strictly monotonic timestamp and reuse cached PlayAuthUser so long batches
    // never degrade to unsigned 403 URLs on transient API hiccups.
    let resolved_user = if let Some(u) = cached_user {
        Some(u.clone())
    } else {
        get_play_auth_user(client, base_url, cookie_header).await
    };
    let sign_secs = next_play_auth_timestamp();

    let signed = if let Some(ref u) = resolved_user {
        sign_play_auth_url(&chosen_raw, u, sign_secs)
    } else {
        append_client_uuid(&chosen_raw)
    };

    Ok((
        ReplayStreamInfo {
            url: signed,
            needs_credentials,
            sub_title,
            start_sec,
        },
        resolved_user,
    ))
}

#[derive(Debug, Clone, PartialEq)]
pub struct PptSlideItem {
    pub id: Option<String>,
    pub image_url: String,
    pub thumb_url: Option<String>,
    pub created_sec: Option<f64>,
    pub note_text: Option<String>,
}

fn resolve_media_url(base_url: &str, raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        return Some(trimmed.to_string());
    }
    if trimmed.starts_with("//") {
        return Some(format!("https:{trimmed}"));
    }
    if trimmed.starts_with('/') {
        return Some(format!("{}{trimmed}", base_url.trim_end_matches('/')));
    }
    if let Ok(base) = Url::parse(&format!("{}/", base_url.trim_end_matches('/'))) {
        if let Ok(joined) = base.join(trimmed) {
            return Some(joined.to_string());
        }
    }
    None
}

fn parse_flexible_sec(v: Option<&Value>) -> Option<f64> {
    let val = v?;
    let num = match val {
        Value::Number(n) => n.as_f64()?,
        Value::String(s) => s.trim().parse::<f64>().ok()?,
        _ => return None,
    };
    if !num.is_finite() {
        return None;
    }
    // Convert millisecond timestamps (e.g. 13 digits) to seconds
    if num > 10_000_000_000.0 {
        Some(num / 1000.0)
    } else {
        Some(num)
    }
}

pub fn parse_ppt_slides_from_payload(body: &Value, base_url: &str) -> (Vec<PptSlideItem>, usize) {
    let root = body
        .get("data")
        .filter(|v| v.is_object())
        .unwrap_or(body);
    let list_val = body
        .get("list")
        .and_then(|v| v.as_array())
        .or_else(|| root.get("list").and_then(|v| v.as_array()));
    let total = body
        .get("total")
        .or_else(|| root.get("total"))
        .and_then(|v| {
            v.as_u64()
                .or_else(|| v.as_str().and_then(|s| s.trim().parse::<u64>().ok()))
        })
        .unwrap_or(0) as usize;

    let Some(list) = list_val else {
        return (Vec::new(), total);
    };

    let mut out = Vec::with_capacity(list.len());
    for entry in list {
        let content_parsed: Option<Value> = match entry.get("content") {
            Some(Value::String(s)) => serde_json::from_str::<Value>(s).ok(),
            Some(Value::Object(m)) => Some(Value::Object(m.clone())),
            _ => None,
        };
        let c_ref = content_parsed.as_ref();

        let raw_img = c_ref
            .and_then(|c| {
                c.get("pptimgurl")
                    .or_else(|| c.get("ppt_img_url"))
                    .or_else(|| c.get("img_url"))
                    .or_else(|| c.get("url"))
                    .or_else(|| c.get("pptthumb"))
            })
            .or_else(|| {
                entry
                    .get("pptimgurl")
                    .or_else(|| entry.get("ppt_img_url"))
                    .or_else(|| entry.get("img_url"))
            })
            .and_then(|v| v.as_str())
            .unwrap_or("");

        let Some(image_url) = resolve_media_url(base_url, raw_img) else {
            continue;
        };

        let thumb_url = c_ref
            .and_then(|c| c.get("pptthumb").and_then(|v| v.as_str()))
            .and_then(|s| resolve_media_url(base_url, s));

        let created_sec = parse_flexible_sec(entry.get("created_sec"))
            .or_else(|| parse_flexible_sec(c_ref.and_then(|c| c.get("created_sec"))))
            .or_else(|| parse_flexible_sec(c_ref.and_then(|c| c.get("created"))))
            .or_else(|| parse_flexible_sec(entry.get("created")));

        let note_text = c_ref
            .and_then(|c| c.get("content").and_then(|v| v.as_str()))
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());

        let id = entry.get("id").and_then(value_to_string);

        out.push(PptSlideItem {
            id,
            image_url,
            thumb_url,
            created_sec,
            note_text,
        });
    }

    (out, total)
}

fn extract_course_meta_from_payload(body: &Value) -> (Option<String>, Option<f64>) {
    let root = body
        .get("data")
        .or_else(|| body.get("result"))
        .unwrap_or(body);
    let item = root
        .get("list")
        .and_then(|v| v.as_array())
        .and_then(|arr| arr.first())
        .or_else(|| {
            body.get("list")
                .and_then(|v| v.as_array())
                .and_then(|arr| arr.first())
        })
        .unwrap_or(root);
    let course_id = item
        .get("course_id")
        .or_else(|| item.get("courseId"))
        .or_else(|| item.get("course"))
        .or_else(|| item.get("id"))
        .and_then(value_to_string);
    let start_sec = item.as_object().and_then(course_start_seconds);
    (course_id, start_sec)
}

pub async fn resolve_session_course_meta(
    client: &reqwest::Client,
    base_url: &str,
    cookie_header: &str,
    sub_id: &str,
) -> Result<(Option<String>, Option<f64>), ApiError> {
    let params = [
        ("all", "1"),
        ("sub_id", sub_id),
        ("with_sub_data", "1"),
        ("show_all", "1"),
        ("show_delete", "2"),
    ];
    match request_json(
        client,
        base_url,
        cookie_header,
        "/courseapi/v2/course-live/search-live-course-list",
        &params,
    )
    .await
    {
        Ok(body) => {
            let (cid, sec) = extract_course_meta_from_payload(&body);
            if cid.is_some() {
                return Ok((cid, sec));
            }
        }
        Err(ApiError::AuthRequired(m)) => return Err(ApiError::AuthRequired(m)),
        Err(_) => {}
    }

    match request_json(
        client,
        base_url,
        cookie_header,
        "/courseapi/v3/portal-home-setting/get-sub-info",
        &[("sub_id", sub_id)],
    )
    .await
    {
        Ok(body) => Ok(extract_course_meta_from_payload(&body)),
        Err(ApiError::AuthRequired(m)) => Err(ApiError::AuthRequired(m)),
        Err(_) => Ok((None, None)),
    }
}

/// Queries SCUT 百步梯学堂's official auto-captured classroom PPT snapshots
/// (`GET /pptnote/v1/schedule/search-ppt`), paginating through all pages.
pub async fn get_session_ppt_list(
    client: &reqwest::Client,
    base_url: &str,
    cookie_header: &str,
    sub_id: &str,
    course_id_hint: Option<&str>,
) -> Result<(Vec<PptSlideItem>, Option<String>, Option<f64>), ApiError> {
    let mut resolved_course_id = course_id_hint
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let mut resolved_start_sec: Option<f64> = None;

    if resolved_course_id.is_none() {
        let (cid, sec) = resolve_session_course_meta(client, base_url, cookie_header, sub_id).await?;
        resolved_course_id = cid;
        resolved_start_sec = sec;
    }

    const PER_PAGE: usize = 100;
    const MAX_PAGES: usize = 20;
    let mut all_slides: Vec<PptSlideItem> = Vec::new();
    let cid_str = resolved_course_id.clone().unwrap_or_default();

    for page in 1..=MAX_PAGES {
        let page_str = page.to_string();
        let per_page_str = PER_PAGE.to_string();
        let mut params: Vec<(&str, &str)> = vec![
            ("sub_id", sub_id),
            ("page", &page_str),
            ("per_page", &per_page_str),
        ];
        if !cid_str.is_empty() {
            params.insert(0, ("course_id", &cid_str));
        }

        let body = request_json(
            client,
            base_url,
            cookie_header,
            "/pptnote/v1/schedule/search-ppt",
            &params,
        )
        .await?;

        let code_ok = match body.get("code") {
            Some(Value::Number(n)) => n.as_i64() == Some(0),
            Some(Value::String(s)) => s.trim() == "0",
            None => true,
            _ => false,
        };
        if !code_ok {
            break;
        }

        let (batch, total) = parse_ppt_slides_from_payload(&body, base_url);
        let batch_len = batch.len();
        all_slides.extend(batch);

        if batch_len == 0 || (total > 0 && all_slides.len() >= total) || batch_len < PER_PAGE {
            break;
        }
    }

    // Preserve chronological slide order while keeping API order for equal timestamps
    let mut indexed: Vec<(usize, PptSlideItem)> = all_slides.into_iter().enumerate().collect();
    indexed.sort_by(|(ia, a), (ib, b)| match (a.created_sec, b.created_sec) {
        (Some(sa), Some(sb)) => sa.total_cmp(&sb).then_with(|| ia.cmp(ib)),
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => ia.cmp(ib),
    });
    let sorted = indexed.into_iter().map(|(_, s)| s).collect();

    Ok((sorted, resolved_course_id, resolved_start_sec))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn flattens_nested_course_list_and_deduplicates_by_sub_id() {
        let body = json!({
            "code": 0,
            "data": {
                "list": [
                    {
                        "title": "机器学习",
                        "sub_list": [
                            { "sub_id": 594442, "sub_title": "第1-2节", "sub_status": "6", "start_at": 1760313600 },
                            { "sub_id": "594442", "sub_title": "第1-2节", "sub_status": 6, "start_at": 1760313600000_i64 }
                        ]
                    }
                ]
            }
        });
        let items = flatten_course_data(&body, "2026-10-13");
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].sub_id, "594442");
        assert_eq!(items[0].course_title, "机器学习");
        assert_eq!(items[0].sub_status, "6");
        assert_eq!(items[0].start_sec, Some(1760313600.0));
    }

    #[test]
    fn extracts_lowest_bitrate_replay_stream_from_save_playback() {
        let payload = json!({
            "code": 0,
            "list": [{
                "sub_title": "2026-10-29第7-8节",
                "content": {
                    "save_playback": {
                        "is_m3u8": "yes",
                        "contents": "https://cdn.example.com/1080p.m3u8",
                        "play_addres_arr": {
                            "超清1080P": "https://cdn.example.com/1080p.m3u8",
                            "标清480P": "https://cdn.example.com/480p.m3u8",
                            "高清720P": "https://cdn.example.com/720p.m3u8"
                        }
                    }
                }
            }]
        });
        let info = extract_replay_from_payload(&payload).unwrap();
        assert_eq!(info.url, "https://cdn.example.com/480p.m3u8");
        assert!(info.needs_credentials);
        assert_eq!(info.sub_title.as_deref(), Some("2026-10-29第7-8节"));

        let signed = append_client_uuid("https://video.jw.scut.edu.cn/play/a.mp4");
        assert!(signed.starts_with("https://video.jw.scut.edu.cn/play/a.mp4?clientUUID="));
        assert_eq!(signed.len(), "https://video.jw.scut.edu.cn/play/a.mp4?clientUUID=".len() + 36);
        assert_eq!(append_client_uuid(&signed), signed);
        let signed2 = append_client_uuid("https://video.jw.scut.edu.cn/play/a.mp4?foo=1");
        assert!(signed2.contains("&clientUUID="));
    }

    #[test]
    fn signs_scut_open_play_auth_and_parses_bearer_cookie() {
        assert_eq!(md5_hex(b""), "d41d8cd98f00b204e9800998ecf8427e");
        assert_eq!(md5_hex(b"abc"), "900150983cd24fb0d6963f7d28e17f72");
        assert_eq!(
            md5_hex(b"message digest"),
            "f96b697d7cb7938d525a2f31aaf161d0"
        );

        let cookie = r#"foo=1; _token=a%3A2%3A%7Bi%3A0%3Bs%3A6%3A%22_token%22%3Bi%3A1%3Bs%3A10%3A%22jwt1234567%22%3B%7D; bar=2"#;
        assert_eq!(
            extract_bearer_token_from_cookie(cookie).as_deref(),
            Some("jwt1234567")
        );

        let user = PlayAuthUser {
            id: "10086".to_string(),
            tenant_id: "21".to_string(),
            account: "202400001234".to_string(),
        };
        let signed = sign_play_auth_url(
            "https://video.jw.scut.edu.cn/play/default/test.mp4",
            &user,
            1700000000,
        );
        // Expected preimage: "/play/default/test.mp4" + "10086" + "21" + "432100004202" + "1700000000"
        let expected_sig = md5_hex(b"/play/default/test.mp410086214321000042021700000000");
        assert!(signed.contains(&format!("&t=10086-1700000000-{expected_sig}")));
    }

    #[test]
    fn parses_search_ppt_payload_with_json_encoded_content() {
        let payload = json!({
            "code": 0,
            "total": 2,
            "list": [
                {
                    "id": 901,
                    "created_sec": 125,
                    "content": "{\"pptimgurl\":\"https://cos.example.com/p1.jpg\",\"pptthumb\":\"https://cos.example.com/p1_s.jpg\",\"content\":\"第一章 绪论\"}"
                },
                {
                    "id": "902",
                    "created_sec": "1790000300000",
                    "content": "{\"pptimgurl\":\"/ppt/img/p2.jpg\"}"
                }
            ]
        });
        let (slides, total) = parse_ppt_slides_from_payload(&payload, "https://video.jw.scut.edu.cn");
        assert_eq!(total, 2);
        assert_eq!(slides.len(), 2);
        assert_eq!(slides[0].image_url, "https://cos.example.com/p1.jpg");
        assert_eq!(slides[0].thumb_url.as_deref(), Some("https://cos.example.com/p1_s.jpg"));
        assert_eq!(slides[0].created_sec, Some(125.0));
        assert_eq!(slides[0].note_text.as_deref(), Some("第一章 绪论"));
        assert_eq!(slides[1].image_url, "https://video.jw.scut.edu.cn/ppt/img/p2.jpg");
        assert_eq!(slides[1].created_sec, Some(1790000300.0));
    }
}
