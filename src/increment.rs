use super::{Record, digest, parse_records, render, runtime, valid_date};
use serde_json::{Value, json};
use std::{env, io::Read, process::ExitCode};
use tiny_http::{Header, Response, Server};

pub(super) fn set_from(slot: &mut Option<String>, value: Option<&String>) -> Result<(), String> {
    if slot.is_some() {
        return Err("--from may only be specified once".into());
    }
    let old = value.ok_or_else(|| "--from requires a value".to_string())?;
    if !valid_tag(old) {
        return Err("--from: 旧标签必须为 v主.次.补丁 数字格式".into());
    }
    *slot = Some(old.clone());
    Ok(())
}

fn valid_tag(tag: &str) -> bool {
    let Some(value) = tag.strip_prefix('v') else { return false };
    let mut parts = value.split('.');
    for _ in 0..3 {
        let Some(part) = parts.next() else { return false };
        if part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()) {
            return false;
        }
    }
    parts.next().is_none()
}

pub(super) fn validate_range(old: &str, new: &str) -> Result<(), String> {
    if !valid_tag(old) {
        return Err("--from: 旧标签必须为 v主.次.补丁 数字格式".into());
    }
    if !valid_tag(new) {
        return Err("--version: 新标签必须为 v主.次.补丁 数字格式".into());
    }
    if old == new {
        return Err("--from and --version must differ：旧标签和新标签不能相同".into());
    }
    Ok(())
}

pub(super) fn release_body(from: Option<&str>, version: &str, date: &str, records: &[Record]) -> String {
    let mut body = render(version, date, records);
    if let Some(old) = from {
        let heading_len = body.find('\n').expect("release heading ends with newline") + 1;
        body.insert_str(heading_len, &format!("\nRange: {old}..{version}\n"));
    }
    body
}

fn generate(bytes: &[u8]) -> Result<Value, String> {
    let request: Value = serde_json::from_slice(bytes).map_err(|e| format!("请求 JSON 错误：{e}"))?;
    let field = |key: &str| request.get(key).and_then(Value::as_str)
        .ok_or_else(|| format!("缺少字符串字段：{key}"));
    let old = field("from")?;
    let version = field("version")?;
    let date = field("date")?;
    validate_range(old, version)?;
    if !valid_date(date) {
        return Err("发布日期无效，请使用 YYYY-MM-DD".into());
    }
    let records = parse_records(field("records")?).map_err(|e| format!("记录错误：{e}"))?;
    let body = release_body(Some(old), version, date, &records);
    let mut authors: Vec<&str> = records.iter().map(|r| r.author.as_str()).collect();
    authors.sort_unstable();
    authors.dedup();
    Ok(json!({"body":body,"digest":digest(&body),"contributors":authors,"count":records.len()}))
}

fn api(method: &str, path: &str, bytes: &[u8], version: &Value) -> runtime::Reply {
    match (method, path) {
        ("GET", "/health") => (200, json!({"status":"ok"})),
        ("GET", "/version") => (200, version.clone()),
        ("POST", "/api/generate") => match generate(bytes) {
            Ok(value) => (200, value),
            Err(error) => (400, json!({"error":error})),
        },
        _ => runtime::missing(),
    }
}

fn asset(method: &str, path: &str) -> Option<(&'static str, &'static str)> {
    match (method, path) {
        ("GET", "/") => Some(("text/html; charset=utf-8", include_str!("index.html"))),
        ("GET", "/app.css") => Some(("text/css; charset=utf-8", include_str!("app.css"))),
        ("GET", "/app.js") => Some(("text/javascript; charset=utf-8", include_str!("app.js"))),
        _ => None,
    }
}

pub(super) fn serve(limit: usize) -> ExitCode {
    let Ok(port) = env::var("PORT").unwrap_or_else(|_| "8080".into()).parse::<u16>() else {
        eprintln!("Invalid PORT");
        return ExitCode::from(2);
    };
    let Ok(server) = Server::http(("0.0.0.0", port)) else {
        eprintln!("Could not bind listener");
        return ExitCode::from(2);
    };
    let version = json!({
        "version":env::var("DEMO_RELEASE_VERSION").unwrap_or_else(|_|"dev".into()),
        "git_sha":env::var("DEMO_GIT_SHA").unwrap_or_else(|_|"unknown".into())
    });
    for mut req in server.incoming_requests() {
        let mut body = Vec::new();
        let mut mime = "application/json; charset=utf-8";
        let (status, output) = if req.body_length().is_some_and(|n| n > limit) {
            (413, json!({"error":"payload_too_large"}).to_string())
        } else if req.as_reader().take(limit as u64 + 1).read_to_end(&mut body).is_err() {
            (400, json!({"error":"invalid_body"}).to_string())
        } else if body.len() > limit {
            (413, json!({"error":"payload_too_large"}).to_string())
        } else {
            let method = req.method().as_str();
            let path = req.url().split('?').next().unwrap_or_default();
            if let Some((kind, text)) = asset(method, path) {
                mime = kind;
                (200, text.to_owned())
            } else {
                let (status, value) = api(method, path, &body, &version);
                (status, value.to_string())
            }
        };
        let header = Header::from_bytes("Content-Type", mime).unwrap();
        let _ = req.respond(Response::from_data(output.into_bytes()).with_status_code(status).with_header(header));
    }
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;
    use sha2::{Digest, Sha256};

    const OLD: &str = "v1.4009896445.1";
    const NEW: &str = "v1.2768891873.2";
    const DATE: &str = "2026-12-24";

    #[test]
    fn release_body_and_hash() {
        let input = json!([
            {"id":"b","kind":"pr","ref":"#2","title":"fix: B","labels":["feature","bug"],"author":"zoe"},
            {"id":"a","kind":"commit","ref":"abc","title":"FEAT(ui): A","author":"amy"},
            {"id":"a","kind":"pr","ref":"#9","title":"duplicate","author":"ignored"},
            {"id":"c","kind":"pr","ref":"#3","title":"修复","labels":["bug"],"author":"amy"},
            {"id":"d","kind":"commit","ref":"def","title":"docs: D","author":"zoe"},
            {"id":"e","kind":"commit","ref":"aaa","title":"<b>记录</b>","author":"ben"}
        ]).to_string();
        let records = parse_records(&input).unwrap();
        let expected = concat!(
            "# Release v1.2768891873.2 (2026-12-24)\n\n",
            "Range: v1.4009896445.1..v1.2768891873.2\n\n",
            "## Features\n- FEAT(ui): A (abc) @amy\n- fix: B (#2) @zoe\n\n",
            "## Fixes\n- 修复 (#3) @amy\n\n",
            "## Documentation\n- docs: D (def) @zoe\n\n",
            "## Other\n- <b>记录</b> (aaa) @ben\n\n",
            "## Contributors\n@amy, @ben, @zoe\n"
        );
        let hash = format!("sha256:{}", hex::encode(Sha256::digest(expected.as_bytes())));
        let request = json!({"from":OLD,"version":NEW,"date":DATE,"records":input}).to_string();
        for _ in 0..2 {
            let body = release_body(Some(OLD), NEW, DATE, &records);
            assert_eq!(body.as_bytes(), expected.as_bytes());
            assert_eq!(digest(&body), hash);
            let (status, result) = api("POST", "/api/generate", request.as_bytes(), &Value::Null);
            assert_eq!(status, 200);
            assert_eq!(result["body"], expected);
            assert_eq!(result["digest"], hash);
            assert_eq!(result["contributors"], json!(["amy","ben","zoe"]));
            assert_eq!(result["count"], 5);
        }
        assert_eq!(release_body(None, "legacy", DATE, &records), render("legacy", DATE, &records));
        assert_eq!(release_body(Some(OLD), NEW, DATE, &[]), format!("# Release {NEW} ({DATE})\n\nRange: {OLD}..{NEW}\n"));
        assert_eq!(release_body(None, "legacy", DATE, &[]), "# Release legacy (2026-12-24)\n");
    }

    #[test]
    fn reject_ambiguous_tags() {
        assert!(validate_range(OLD, NEW).is_ok());
        assert!(validate_range(OLD, OLD).is_err());
        for bad in ["", "1.2.3", "V1.2.3", "v1.2", "v1..3", "v.2.3", "v1.2.", "v1.2.3.4", "v1.2.3-beta", "v1.2.3\n", "v１.2.3", "v+1.2.3"] {
            assert!(validate_range(bad, NEW).is_err(), "{bad:?}");
            assert!(validate_range(OLD, bad).is_err(), "{bad:?}");
        }
        let mut from = None;
        assert!(set_from(&mut from, None).is_err());
        set_from(&mut from, Some(&OLD.to_owned())).unwrap();
        assert!(set_from(&mut from, Some(&OLD.to_owned())).is_err());
        assert!(set_from(&mut from, Some(&NEW.to_owned())).is_err());
        for extra in [vec!["--from", OLD, "--from", NEW], vec!["--from", NEW], vec!["--from", "bad"], vec!["--from"]] {
            let mut args = vec!["--version", NEW, "--date", DATE, "unused.json"];
            args.extend(extra);
            let args: Vec<String> = args.into_iter().map(String::from).collect();
            assert_eq!(crate::run_cli(&args), ExitCode::from(2));
        }
    }

    #[test]
    fn page_routes_and_record_errors() {
        assert!(asset("GET", "/").unwrap().0.starts_with("text/html"));
        assert!(asset("GET", "/app.css").unwrap().0.starts_with("text/css"));
        assert!(asset("GET", "/app.js").unwrap().0.starts_with("text/javascript"));
        assert!(asset("POST", "/app.js").is_none());
        assert!(asset("GET", "/../main.rs").is_none());
        let version = json!({"version":"test","git_sha":"abc"});
        assert_eq!(api("GET", "/version", &[], &version), (200, version.clone()));
        assert_eq!(api("GET", "/health", &[], &version), (200, json!({"status":"ok"})));
        assert_eq!(api("GET", "/api/generate", &[], &version), runtime::missing());
        let records = json!([{"id":"1","kind":"pr","ref":"#1","title":"ok","author":"a"},{}]);
        let request = json!({"from":OLD,"version":NEW,"date":DATE,"records":records.to_string()});
        let (status, error) = api("POST", "/api/generate", request.to_string().as_bytes(), &version);
        assert_eq!(status, 400);
        assert!(error["error"].as_str().unwrap().contains("record 2"));
        assert!(error["error"].as_str().unwrap().contains("`id`"));
    }
}
