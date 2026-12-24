mod runtime;
mod increment;

use serde_json::Value;
use sha2::Digest;
use std::process::ExitCode;

#[derive(Debug, PartialEq)]
struct Record {
    id: String,
    class: Class,
    title: String,
    ref_: String,
    author: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Class {
    Feature,
    Fix,
    Docs,
    Other,
}

fn classify(labels: &[String], title: &str) -> Class {
    let has = |names: &[&str]| labels.iter().any(|l| names.contains(&l.as_str()));
    if has(&["feature", "enhancement"]) {
        return Class::Feature;
    }
    if has(&["bug", "fix"]) {
        return Class::Fix;
    }
    if has(&["docs", "documentation"]) {
        return Class::Docs;
    }
    let lower = title.to_ascii_lowercase();
    let t = lower.trim_start();
    let feat_prefix = if t.starts_with("feat:") {
        true
    } else if let Some(rest) = t.strip_prefix("feat(") {
        rest.split_once("):")
            .map(|(scope, _)| !scope.contains('(') && !scope.contains(')'))
            .unwrap_or(false)
    } else {
        false
    };
    if feat_prefix {
        return Class::Feature;
    }
    if t.starts_with("fix:") {
        return Class::Fix;
    }
    if t.starts_with("docs:") {
        return Class::Docs;
    }
    Class::Other
}

fn parse_records(text: &str) -> Result<Vec<Record>, String> {
    let value: Value = serde_json::from_str(text).map_err(|e| format!("invalid JSON: {e}"))?;
    let arr = match value {
        Value::Array(a) => a,
        _ => return Err("input must be a JSON array".to_string()),
    };
    let mut records = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for (i, item) in arr.iter().enumerate() {
        let n = i + 1;
        let get_str = |key: &str| -> Result<String, String> {
            item.get(key)
                .and_then(Value::as_str)
                .map(str::to_string)
                .ok_or_else(|| format!("record {n}: missing or invalid field `{key}`"))
        };
        let id = get_str("id")?;
        let kind = get_str("kind")?;
        if kind != "commit" && kind != "pr" {
            return Err(format!(
                "record {n}: field `kind` must be \"commit\" or \"pr\""
            ));
        }
        let ref_ = get_str("ref")?;
        let title = get_str("title")?;
        let author = get_str("author")?;
        let labels: Vec<String> = match item.get("labels") {
            None => Vec::new(),
            Some(Value::Array(ls)) => {
                let mut out = Vec::new();
                for l in ls {
                    match l.as_str() {
                        Some(s) => out.push(s.to_string()),
                        None => {
                            return Err(format!(
                                "record {n}: field `labels` must be a string array"
                            ))
                        }
                    }
                }
                out
            }
            Some(_) => {
                return Err(format!(
                    "record {n}: field `labels` must be a string array"
                ))
            }
        };
        if !seen.insert(id.clone()) {
            continue;
        }
        records.push(Record {
            class: classify(&labels, &title),
            id,
            title,
            ref_,
            author,
        });
    }
    Ok(records)
}

fn render(version: &str, date: &str, records: &[Record]) -> String {
    let mut out = format!("# Release {version} ({date})\n");
    let sections: [(&str, Class); 4] = [
        ("Features", Class::Feature),
        ("Fixes", Class::Fix),
        ("Documentation", Class::Docs),
        ("Other", Class::Other),
    ];
    for (name, class) in sections {
        let mut group: Vec<&Record> = records.iter().filter(|r| r.class == class).collect();
        if group.is_empty() {
            continue;
        }
        group.sort_by(|a, b| a.id.as_bytes().cmp(b.id.as_bytes()));
        out.push('\n');
        out.push_str(&format!("## {name}\n"));
        for r in group {
            out.push_str(&format!("- {} ({}) @{}\n", r.title, r.ref_, r.author));
        }
    }
    let mut authors: Vec<&str> = records.iter().map(|r| r.author.as_str()).collect();
    authors.sort_by(|a, b| a.as_bytes().cmp(b.as_bytes()));
    authors.dedup();
    if !authors.is_empty() {
        out.push('\n');
        out.push_str("## Contributors\n");
        let line: Vec<String> = authors.iter().map(|a| format!("@{a}")).collect();
        out.push_str(&line.join(", "));
        out.push('\n');
    }
    out
}

fn digest(body: &str) -> String {
    let mut h = sha2::Sha256::new();
    h.update(body.as_bytes());
    format!("sha256:{}", hex::encode(h.finalize()))
}

fn valid_date(s: &str) -> bool {
    let ok = s.len() == 10
        && s.as_bytes()[4] == b'-'
        && s.as_bytes()[7] == b'-'
        && s.bytes()
            .enumerate()
            .all(|(i, b)| i == 4 || i == 7 || b.is_ascii_digit());
    if !ok {
        return false;
    }
    chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d").is_ok()
}

fn run_cli(args: &[String]) -> ExitCode {
    let mut version: Option<String> = None;
    let mut from: Option<String> = None;
    let mut date: Option<String> = None;
    let mut digest_only = false;
    let mut input: Option<String> = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--from" => {
                i += 1;
                if let Err(e) = increment::set_from(&mut from, args.get(i)) {
                    eprintln!("error: {e}");
                    return ExitCode::from(2);
                }
            }
            "--version" => {
                i += 1;
                match args.get(i) {
                    Some(v) => version = Some(v.clone()),
                    None => {
                        eprintln!("error: --version requires a value");
                        return ExitCode::from(2);
                    }
                }
            }
            "--date" => {
                i += 1;
                match args.get(i) {
                    Some(v) => date = Some(v.clone()),
                    None => {
                        eprintln!("error: --date requires a value");
                        return ExitCode::from(2);
                    }
                }
            }
            "--digest" => digest_only = true,
            other => {
                if input.is_none() && !other.starts_with('-') {
                    input = Some(other.to_string());
                } else {
                    eprintln!("error: unexpected argument `{other}`");
                    return ExitCode::from(2);
                }
            }
        }
        i += 1;
    }
    let (Some(version), Some(date), Some(input)) = (version, date, input) else {
        eprintln!("error: usage: relnotes --version <VERSION> --date <YYYY-MM-DD> [--digest] <INPUT.json>");
        return ExitCode::from(2);
    };
    if let Some(old) = from.as_deref() {
        if let Err(e) = increment::validate_range(old, &version) {
            eprintln!("error: {e}");
            return ExitCode::from(2);
        }
    }
    if !valid_date(&date) {
        eprintln!("error: invalid date `{date}`, expected YYYY-MM-DD");
        return ExitCode::from(2);
    }
    let text = match std::fs::read_to_string(&input) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("error: cannot read `{input}`: {e}");
            return ExitCode::from(2);
        }
    };
    let records = match parse_records(&text) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("error: {e}");
            return ExitCode::from(2);
        }
    };
    let body = increment::release_body(from.as_deref(), &version, &date, &records);
    if digest_only {
        println!("{}", digest(&body));
    } else {
        print!("{body}");
    }
    ExitCode::SUCCESS
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("serve") {
        return increment::serve(65536);
    }
    run_cli(&args)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_json() -> &'static str {
        r##"[
          {"id":"b2","kind":"pr","ref":"#12","title":"fix: crash on startup","author":"bob"},
          {"id":"a1","kind":"commit","ref":"abc1234","title":"feat: add export","labels":["enhancement"],"author":"alice"},
          {"id":"b2","kind":"pr","ref":"#12","title":"duplicate","author":"mallory"},
          {"id":"c3","kind":"commit","ref":"def5678","title":"docs: update readme","author":"alice"},
          {"id":"d4","kind":"pr","ref":"#9","title":"misc cleanup","author":"张三"}
        ]"##
    }

    #[test]
    fn full_output_bytes() {
        let recs = parse_records(sample_json()).unwrap();
        let body = render("v1.0.0", "2026-11-12", &recs);
        let expected = "# Release v1.0.0 (2026-11-12)\n\n## Features\n- feat: add export (abc1234) @alice\n\n## Fixes\n- fix: crash on startup (#12) @bob\n\n## Documentation\n- docs: update readme (def5678) @alice\n\n## Other\n- misc cleanup (#9) @张三\n\n## Contributors\n@alice, @bob, @张三\n";
        assert_eq!(body, expected);
        assert!(body.ends_with('\n'));
        assert!(!body.ends_with("\n\n"));
    }

    #[test]
    fn label_priority_beats_prefix() {
        let recs = parse_records(
            r##"[{"id":"x","kind":"pr","ref":"#1","title":"fix: labelled feature","labels":["feature"],"author":"a"}]"##,
        )
        .unwrap();
        assert_eq!(recs[0].class, Class::Feature);
    }

    #[test]
    fn prefix_case_insensitive_and_scope() {
        let recs = parse_records(
            r##"[
              {"id":"1","kind":"commit","ref":"a","title":"FEAT(core): thing","author":"a"},
              {"id":"2","kind":"commit","ref":"b","title":"Fix: bug","author":"a"},
              {"id":"3","kind":"commit","ref":"c","title":"DOCS: doc","author":"a"}
            ]"##,
        )
        .unwrap();
        assert_eq!(recs[0].class, Class::Feature);
        assert_eq!(recs[1].class, Class::Fix);
        assert_eq!(recs[2].class, Class::Docs);
    }

    #[test]
    fn empty_array_minimal_output() {
        let recs = parse_records("[]").unwrap();
        let body = render("v2", "2026-01-01", &recs);
        assert_eq!(body, "# Release v2 (2026-01-01)\n");
    }

    #[test]
    fn empty_sections_omitted() {
        let recs = parse_records(
            r##"[{"id":"1","kind":"commit","ref":"a","title":"nope","author":"x"}]"##,
        )
        .unwrap();
        let body = render("v1", "2026-01-01", &recs);
        assert!(!body.contains("## Features"));
        assert!(!body.contains("## Fixes"));
        assert!(!body.contains("## Documentation"));
        assert!(body.contains("## Other"));
        assert!(body.contains("## Contributors"));
    }

    #[test]
    fn error_reports_one_based_record_index() {
        let err = parse_records(
            r##"[{"id":"1","kind":"commit","ref":"a","title":"t","author":"a"},{"id":"2"}]"##,
        )
        .unwrap_err();
        assert!(err.contains("record 2"), "got: {err}");
    }

    #[test]
    fn invalid_kind_and_labels_errors() {
        assert!(parse_records(
            r##"[{"id":"1","kind":"tag","ref":"a","title":"t","author":"a"}]"##
        )
        .is_err());
        assert!(parse_records(
            r##"[{"id":"1","kind":"commit","ref":"a","title":"t","author":"a","labels":"x"}]"##
        )
        .is_err());
        assert!(parse_records("not json").is_err());
        assert!(parse_records("{}").is_err());
    }

    #[test]
    fn group_sorting_by_id_bytes() {
        let recs = parse_records(
            r##"[
              {"id":"b","kind":"commit","ref":"1","title":"feat: b","author":"a"},
              {"id":"a","kind":"commit","ref":"2","title":"feat: a","author":"a"}
            ]"##,
        )
        .unwrap();
        let body = render("v1", "2026-01-01", &recs);
        let pos_a = body.find("feat: a").unwrap();
        let pos_b = body.find("feat: b").unwrap();
        assert!(pos_a < pos_b);
    }

    #[test]
    fn digest_stable_and_matches_body() {
        let recs = parse_records(sample_json()).unwrap();
        let body = render("v1.0.0", "2026-11-12", &recs);
        let d1 = digest(&body);
        let d2 = digest(&body);
        assert_eq!(d1, d2);
        assert!(d1.starts_with("sha256:"));
        assert_eq!(d1.len(), "sha256:".len() + 64);
        let mut h = sha2::Sha256::new();
        sha2::Digest::update(&mut h, body.as_bytes());
        assert_eq!(d1, format!("sha256:{}", hex::encode(h.finalize())));
    }

    #[test]
    fn date_validation() {
        assert!(valid_date("2026-11-12"));
        assert!(!valid_date("2026-13-01"));
        assert!(!valid_date("2026-1-1"));
        assert!(!valid_date("not-a-date"));
    }

    #[test]
    fn dedup_keeps_first_occurrence() {
        let recs = parse_records(sample_json()).unwrap();
        assert_eq!(recs.len(), 4);
        // First occurrence of id "b2" is the first input record.
        assert_eq!(recs[0].id, "b2");
        assert_eq!(recs[0].title, "fix: crash on startup");
        assert_eq!(recs[0].author, "bob");
        assert!(recs.iter().all(|r| r.title != "duplicate"));
        let body = render("v1", "2026-01-01", &recs);
        assert!(!body.contains("mallory"));
    }
}
