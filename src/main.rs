mod runtime;

use serde_json::Value;
use sha2::Digest;
use std::process::ExitCode;

#[derive(Debug, Clone, PartialEq, Eq)]
enum Group {
    Feature,
    Fix,
    Docs,
    Other,
}

#[derive(Debug, Clone)]
struct Record {
    id: String,
    ref_: String,
    title: String,
    author: String,
    group: Group,
}

fn classify(labels: &[String], title: &str) -> Group {
    let has = |names: &[&str]| labels.iter().any(|l| names.iter().any(|n| l == n));
    if has(&["feature", "enhancement"]) {
        return Group::Feature;
    }
    if has(&["bug", "fix"]) {
        return Group::Fix;
    }
    if has(&["docs", "documentation"]) {
        return Group::Docs;
    }
    let lower = title.to_ascii_lowercase();
    if lower.starts_with("feat:") {
        return Group::Feature;
    }
    if let Some(rest) = lower.strip_prefix("feat(") {
        if let Some(close) = rest.find(')') {
            if rest.as_bytes().get(close + 1) == Some(&b':') {
                return Group::Feature;
            }
        }
    }
    if lower.starts_with("fix:") {
        return Group::Fix;
    }
    if lower.starts_with("docs:") {
        return Group::Docs;
    }
    Group::Other
}

fn parse_records(input: &str) -> Result<Vec<Record>, String> {
    let value: Value =
        serde_json::from_str(input).map_err(|e| format!("input is not valid JSON: {e}"))?;
    let arr = value
        .as_array()
        .ok_or_else(|| "input JSON must be an array".to_string())?;
    let mut records = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    for (i, item) in arr.iter().enumerate() {
        let n = i + 1;
        let err = |msg: &str| format!("record {n}: {msg}");
        let obj = item
            .as_object()
            .ok_or_else(|| err("record must be a JSON object"))?;
        let id = obj
            .get("id")
            .and_then(Value::as_str)
            .ok_or_else(|| err("missing or invalid required field 'id' (string)"))?;
        let kind = obj
            .get("kind")
            .and_then(Value::as_str)
            .ok_or_else(|| err("missing or invalid required field 'kind' (string)"))?;
        if kind != "commit" && kind != "pr" {
            return Err(err("field 'kind' must be \"commit\" or \"pr\""));
        }
        let ref_ = obj
            .get("ref")
            .and_then(Value::as_str)
            .ok_or_else(|| err("missing or invalid required field 'ref' (string)"))?;
        let title = obj
            .get("title")
            .and_then(Value::as_str)
            .ok_or_else(|| err("missing or invalid required field 'title' (string)"))?;
        let author = obj
            .get("author")
            .and_then(Value::as_str)
            .ok_or_else(|| err("missing or invalid required field 'author' (string)"))?;
        let labels: Vec<String> = match obj.get("labels") {
            None => Vec::new(),
            Some(Value::Array(items)) => {
                let mut out = Vec::new();
                for l in items {
                    match l.as_str() {
                        Some(s) => out.push(s.to_string()),
                        None => return Err(err("field 'labels' must be an array of strings")),
                    }
                }
                out
            }
            Some(_) => return Err(err("field 'labels' must be an array of strings")),
        };
        if seen.iter().any(|s| s == id) {
            continue;
        }
        seen.push(id.to_string());
        records.push(Record {
            id: id.to_string(),
            ref_: ref_.to_string(),
            title: title.to_string(),
            author: author.to_string(),
            group: classify(&labels, title),
        });
    }
    Ok(records)
}

fn render(version: &str, date: &str, records: &[Record]) -> String {
    let mut body = format!("# Release {version} ({date})\n");
    let mut sorted: Vec<&Record> = records.iter().collect();
    sorted.sort_by(|a, b| a.id.as_bytes().cmp(b.id.as_bytes()));
    let sections = [
        (Group::Feature, "Features"),
        (Group::Fix, "Fixes"),
        (Group::Docs, "Documentation"),
        (Group::Other, "Other"),
    ];
    for (group, heading) in sections {
        let items: Vec<&&Record> = sorted.iter().filter(|r| r.group == group).collect();
        if items.is_empty() {
            continue;
        }
        body.push_str(&format!("\n## {heading}\n"));
        for r in items {
            body.push_str(&format!("- {} ({}) @{}\n", r.title, r.ref_, r.author));
        }
    }
    let mut authors: Vec<&str> = records.iter().map(|r| r.author.as_str()).collect();
    authors.sort_by(|a, b| a.as_bytes().cmp(b.as_bytes()));
    authors.dedup();
    if !authors.is_empty() {
        body.push_str("\n## Contributors\n");
        let line = authors
            .iter()
            .map(|a| format!("@{a}"))
            .collect::<Vec<_>>()
            .join(", ");
        body.push_str(&line);
        body.push('\n');
    }
    body
}

fn digest(body: &str) -> String {
    let mut h = sha2::Sha256::new();
    h.update(body.as_bytes());
    format!("sha256:{}", hex::encode(h.finalize()))
}

fn valid_date(s: &str) -> bool {
    let b = s.as_bytes();
    if b.len() != 10 || b[4] != b'-' || b[7] != b'-' {
        return false;
    }
    if !b
        .iter()
        .enumerate()
        .all(|(i, c)| i == 4 || i == 7 || c.is_ascii_digit())
    {
        return false;
    }
    chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d").is_ok()
}

fn fail(msg: &str) -> ExitCode {
    eprintln!("error: {msg}");
    ExitCode::from(2)
}

fn run_cli(args: &[String]) -> ExitCode {
    let mut version: Option<String> = None;
    let mut date: Option<String> = None;
    let mut digest_flag = false;
    let mut input: Option<String> = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--version" => {
                i += 1;
                match args.get(i) {
                    Some(v) if !v.starts_with("--") => version = Some(v.clone()),
                    _ => return fail("--version requires a value"),
                }
            }
            "--date" => {
                i += 1;
                match args.get(i) {
                    Some(v) if !v.starts_with("--") => date = Some(v.clone()),
                    _ => return fail("--date requires a value"),
                }
            }
            "--digest" => digest_flag = true,
            other => {
                if other.starts_with("--") {
                    return fail(&format!("unknown option: {other}"));
                }
                if input.is_some() {
                    return fail("exactly one input path is allowed");
                }
                input = Some(other.to_string());
            }
        }
        i += 1;
    }
    let Some(version) = version else {
        return fail("missing required option --version <VERSION>");
    };
    let Some(date) = date else {
        return fail("missing required option --date <YYYY-MM-DD>");
    };
    if !valid_date(&date) {
        return fail(&format!("invalid date '{date}': expected YYYY-MM-DD"));
    }
    let Some(path) = input else {
        return fail("missing input JSON path");
    };
    let content = match std::fs::read_to_string(&path) {
        Ok(c) => c,
        Err(e) => return fail(&format!("cannot read input file '{path}': {e}")),
    };
    let records = match parse_records(&content) {
        Ok(r) => r,
        Err(e) => return fail(&e),
    };
    let body = render(&version, &date, &records);
    if digest_flag {
        println!("{}", digest(&body));
    } else {
        print!("{body}");
    }
    ExitCode::SUCCESS
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().is_some_and(|a| a == "serve") {
        return runtime::serve(65536, |_, _, _| runtime::missing());
    }
    run_cli(&args)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_json() -> &'static str {
        r##"[
            {"id":"b2","kind":"commit","ref":"abc1234","title":"fix: crash on empty input","labels":["bug"],"author":"alice"},
            {"id":"a1","kind":"pr","ref":"#12","title":"feat(ui): add dark mode","labels":[],"author":"Bob"},
            {"id":"b2","kind":"commit","ref":"zzz9999","title":"duplicate id kept out","author":"mallory"},
            {"id":"c3","kind":"pr","ref":"#13","title":"update readme","labels":["documentation"],"author":"alice"},
            {"id":"d4","kind":"commit","ref":"def5678","title":"chore: bump deps","author":"张三"}
        ]"##
    }

    #[test]
    fn full_body_exact_bytes() {
        let records = parse_records(sample_json()).unwrap();
        let body = render("v1.0.0", "2026-11-12", &records);
        let expected = "# Release v1.0.0 (2026-11-12)\n\n## Features\n- feat(ui): add dark mode (#12) @Bob\n\n## Fixes\n- fix: crash on empty input (abc1234) @alice\n\n## Documentation\n- update readme (#13) @alice\n\n## Other\n- chore: bump deps (def5678) @张三\n\n## Contributors\n@Bob, @alice, @张三\n";
        assert_eq!(body, expected);
    }

    #[test]
    fn dedup_keeps_first_occurrence() {
        let records = parse_records(sample_json()).unwrap();
        assert_eq!(records.len(), 4);
        let b2 = records.iter().find(|r| r.id == "b2").unwrap();
        assert_eq!(b2.title, "fix: crash on empty input");
        assert!(!records.iter().any(|r| r.author == "mallory"));
    }

    #[test]
    fn group_priority_labels_before_title() {
        // Title says fix but label feature wins; label order feature > fix > docs.
        let json = r##"[
            {"id":"1","kind":"pr","ref":"#1","title":"fix: something","labels":["enhancement"],"author":"a"},
            {"id":"2","kind":"pr","ref":"#2","title":"x","labels":["docs","bug"],"author":"a"},
            {"id":"3","kind":"pr","ref":"#3","title":"FEAT: caps","author":"a"},
            {"id":"4","kind":"pr","ref":"#4","title":"Docs: caps","author":"a"},
            {"id":"5","kind":"pr","ref":"#5","title":"feat(ui)junk): not a scope","author":"a"}
        ]"##;
        let records = parse_records(json).unwrap();
        assert_eq!(records[0].group, Group::Feature);
        assert_eq!(records[1].group, Group::Fix);
        assert_eq!(records[2].group, Group::Feature);
        assert_eq!(records[3].group, Group::Docs);
        assert_eq!(records[4].group, Group::Other);
    }

    #[test]
    fn feat_scope_requires_colon_after_paren() {
        assert_eq!(classify(&[], "feat(core): x"), Group::Feature);
        assert_eq!(classify(&[], "feat(ui)junk): x"), Group::Other);
        assert_eq!(classify(&[], "feat(nope x"), Group::Other);
        assert_eq!(classify(&[], "feat:plain"), Group::Feature);
    }

    #[test]
    fn byte_order_sort_within_group() {
        let json = r#"[
            {"id":"z9","kind":"commit","ref":"r1","title":"fix: z","author":"a"},
            {"id":"a0","kind":"commit","ref":"r2","title":"fix: a","author":"a"},
            {"id":"m5","kind":"commit","ref":"r3","title":"fix: m","author":"a"}
        ]"#;
        let records = parse_records(json).unwrap();
        let body = render("v2", "2026-01-01", &records);
        let expected = "# Release v2 (2026-01-01)\n\n## Fixes\n- fix: a (r2) @a\n- fix: m (r3) @a\n- fix: z (r1) @a\n\n## Contributors\n@a\n";
        assert_eq!(body, expected);
    }

    #[test]
    fn empty_array_omits_all_sections() {
        let records = parse_records("[]").unwrap();
        let body = render("v1.0.0", "2026-11-12", &records);
        assert_eq!(body, "# Release v1.0.0 (2026-11-12)\n");
    }

    #[test]
    fn empty_groups_omitted() {
        let json = r#"[{"id":"1","kind":"commit","ref":"r","title":"fix: only","author":"a"}]"#;
        let records = parse_records(json).unwrap();
        let body = render("v1", "2026-01-01", &records);
        assert!(!body.contains("## Features"));
        assert!(!body.contains("## Documentation"));
        assert!(!body.contains("## Other"));
        assert!(body.ends_with("@a\n"));
        assert!(!body.ends_with("\n\n"));
    }

    #[test]
    fn digest_stable_and_matches_body() {
        let records = parse_records(sample_json()).unwrap();
        let body = render("v1.0.0", "2026-11-12", &records);
        let d1 = digest(&body);
        let d2 = digest(&body);
        assert_eq!(d1, d2);
        assert!(d1.starts_with("sha256:"));
        assert_eq!(d1.len(), "sha256:".len() + 64);
        assert!(d1[7..]
            .chars()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()));
    }

    #[test]
    fn error_reports_one_based_record_index() {
        let json = r#"[
            {"id":"1","kind":"commit","ref":"r","title":"t","author":"a"},
            {"id":"2","kind":"commit","ref":"r","title":"t"}
        ]"#;
        let err = parse_records(json).unwrap_err();
        assert!(err.contains("record 2"), "got: {err}");
        assert!(err.contains("author"));
    }

    #[test]
    fn invalid_kind_and_labels_errors() {
        let bad_kind = r#"[{"id":"1","kind":"issue","ref":"r","title":"t","author":"a"}]"#;
        assert!(parse_records(bad_kind).unwrap_err().contains("record 1"));
        let bad_labels = r#"[{"id":"1","kind":"commit","ref":"r","title":"t","labels":"bug","author":"a"}]"#;
        assert!(parse_records(bad_labels).unwrap_err().contains("labels"));
        let bad_label_item = r#"[{"id":"1","kind":"commit","ref":"r","title":"t","labels":[1],"author":"a"}]"#;
        assert!(parse_records(bad_label_item)
            .unwrap_err()
            .contains("record 1"));
        assert!(parse_records("not json").is_err());
        assert!(parse_records("{}").is_err());
    }

    #[test]
    fn date_validation() {
        assert!(valid_date("2026-11-12"));
        assert!(!valid_date("2026-13-01"));
        assert!(!valid_date("2026-02-30"));
        assert!(!valid_date("2026-1-1"));
        assert!(!valid_date("abcd-11-12"));
    }

    #[test]
    fn chinese_and_unicode_titles() {
        let json = r##"[{"id":"1","kind":"pr","ref":"#7","title":"feat: 支持中文标题","author":"李四"}]"##;
        let records = parse_records(json).unwrap();
        let body = render("v1", "2026-01-01", &records);
        assert!(body.contains("- feat: 支持中文标题 (#7) @李四\n"));
        assert!(body.contains("## Contributors\n@李四\n"));
    }
}
