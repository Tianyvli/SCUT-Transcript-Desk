use crate::models::{today_shanghai, CourseSession};
use regex::Regex;
use reqwest::header::{HeaderMap, HeaderValue, ACCEPT, COOKIE, REFERER, USER_AGENT};
use serde_json::{Map, Value};
use std::collections::HashMap;
use std::sync::OnceLock;
use std::time::Duration;
use url::Url;

const BROWSER_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36 Edg/131.0.0.0";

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
    headers.insert(ACCEPT, HeaderValue::from_static("application/json"));
    headers.insert(USER_AGENT, HeaderValue::from_static(BROWSER_UA));
    if let Ok(referer) = HeaderValue::from_str(&format!("{}/", base_url.trim_end_matches('/'))) {
        headers.insert(REFERER, referer);
    }
    if !cookie_header.is_empty() {
        let cookie_val = HeaderValue::from_str(cookie_header)
            .map_err(|_| ApiError::AuthRequired("Cookie 头部格式无效，请重新登录。".to_string()))?;
        headers.insert(COOKIE, cookie_val);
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

                    out.push(CourseSession {
                        sub_id: id,
                        course_title,
                        sub_title,
                        course_date: requested_date.to_string(),
                        sub_status,
                        start_sec: course_start_seconds(&context),
                        export_status: "pending".to_string(),
                        exported_file: None,
                        exported_at: None,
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
}
