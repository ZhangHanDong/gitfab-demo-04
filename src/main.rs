mod runtime;

use serde_json::Value;
use sha2::Digest;
use std::io::Write;
use std::process::ExitCode;

#[derive(Debug, Clone, PartialEq, Eq)]
struct Record {
    id: String,
    kind: String,
    ref_: String,
    title: String,
    labels: Vec<String>,
    author: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Group {
    Feature,
    Fix,
    Docs,
    Other,
}

fn parse_records(input: &str) -> Result<Vec<Record>, String> {
    let value: Value =
        serde_json::from_str(input).map_err(|e| format!("input is not valid JSON: {e}"))?;
    let array = match value {
        Value::Array(a) => a,
        _ => return Err("top-level JSON value must be an array".to_string()),
    };
    let mut out: Vec<Record> = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    for (i, item) in array.iter().enumerate() {
        let n = i + 1;
        let obj = item
            .as_object()
            .ok_or_else(|| format!("record {n}: expected a JSON object"))?;
        let get_str = |field: &str| -> Result<String, String> {
            match obj.get(field) {
                Some(Value::String(s)) => Ok(s.clone()),
                Some(_) => Err(format!("record {n}: field '{field}' must be a string")),
                None => Err(format!("record {n}: missing required field '{field}'")),
            }
        };
        let id = get_str("id")?;
        let kind = get_str("kind")?;
        if kind != "commit" && kind != "pr" {
            return Err(format!(
                "record {n}: field 'kind' must be \"commit\" or \"pr\""
            ));
        }
        let ref_ = get_str("ref")?;
        let title = get_str("title")?;
        let author = get_str("author")?;
        let labels = match obj.get("labels") {
            None => Vec::new(),
            Some(Value::Array(items)) => {
                let mut ls = Vec::with_capacity(items.len());
                for item in items {
                    match item {
                        Value::String(s) => ls.push(s.clone()),
                        _ => {
                            return Err(format!(
                                "record {n}: field 'labels' must be an array of strings"
                            ));
                        }
                    }
                }
                ls
            }
            Some(_) => {
                return Err(format!("record {n}: field 'labels' must be an array of strings"));
            }
        };
        if seen.iter().any(|s| s == &id) {
            continue;
        }
        seen.push(id.clone());
        out.push(Record {
            id,
            kind,
            ref_,
            title,
            labels,
            author,
        });
    }
    Ok(out)
}

/// Returns true when the (already lowercased) title matches `feat(scope): ...`,
/// i.e. the first `)` is immediately followed by `:`.
fn has_feat_scope_prefix(lower: &str) -> bool {
    let Some(rest) = lower.strip_prefix("feat(") else {
        return false;
    };
    match rest.find(')') {
        Some(close) => rest.as_bytes()[close + 1..].starts_with(b":"),
        None => false,
    }
}

fn classify(record: &Record) -> Group {
    let has = |names: &[&str]| record.labels.iter().any(|l| names.contains(&l.as_str()));
    if has(&["feature", "enhancement"]) {
        return Group::Feature;
    }
    if has(&["bug", "fix"]) {
        return Group::Fix;
    }
    if has(&["docs", "documentation"]) {
        return Group::Docs;
    }
    let lower = record.title.to_ascii_lowercase();
    if lower.starts_with("feat:") || has_feat_scope_prefix(&lower) {
        return Group::Feature;
    }
    if lower.starts_with("fix:") {
        return Group::Fix;
    }
    if lower.starts_with("docs:") {
        return Group::Docs;
    }
    Group::Other
}

fn render(version: &str, date: &str, records: &[Record]) -> String {
    let mut out = format!("# Release {version} ({date})\n");
    let groups = [
        (Group::Feature, "Features"),
        (Group::Fix, "Fixes"),
        (Group::Docs, "Documentation"),
        (Group::Other, "Other"),
    ];
    let mut sections: Vec<String> = Vec::new();
    for (group, heading) in groups {
        let mut items: Vec<&Record> = records
            .iter()
            .filter(|r| classify(r) == group)
            .collect();
        if items.is_empty() {
            continue;
        }
        items.sort_by(|a, b| a.id.as_bytes().cmp(b.id.as_bytes()));
        let mut section = format!("## {heading}\n");
        for item in items {
            section.push_str(&format!("- {} ({}) @{}\n", item.title, item.ref_, item.author));
        }
        sections.push(section);
    }
    let mut contributors: Vec<&str> = records.iter().map(|r| r.author.as_str()).collect();
    contributors.sort_by(|a, b| a.as_bytes().cmp(b.as_bytes()));
    contributors.dedup();
    if !contributors.is_empty() {
        let mut section = String::from("## Contributors\n");
        let line = contributors
            .iter()
            .map(|a| format!("@{a}"))
            .collect::<Vec<_>>()
            .join(", ");
        section.push_str(&line);
        section.push('\n');
        sections.push(section);
    }
    for section in &sections {
        out.push('\n');
        out.push_str(section);
    }
    out
}

fn digest(body: &str) -> String {
    let mut hasher = sha2::Sha256::new();
    hasher.update(body.as_bytes());
    format!("sha256:{}", hex::encode(hasher.finalize()))
}

fn valid_date(date: &str) -> bool {
    let bytes = date.as_bytes();
    if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return false;
    }
    if !bytes
        .iter()
        .enumerate()
        .all(|(i, b)| i == 4 || i == 7 || b.is_ascii_digit())
    {
        return false;
    }
    chrono::NaiveDate::parse_from_str(date, "%Y-%m-%d").is_ok()
}

struct Args {
    version: String,
    date: String,
    digest: bool,
    input: String,
}

fn parse_args(argv: &[String]) -> Result<Args, String> {
    let mut version: Option<String> = None;
    let mut date: Option<String> = None;
    let mut digest_flag = false;
    let mut input: Option<String> = None;
    let mut i = 0;
    while i < argv.len() {
        let arg = argv[i].as_str();
        match arg {
            "--version" => {
                i += 1;
                let value = argv
                    .get(i)
                    .ok_or_else(|| "--version requires a value".to_string())?;
                if version.is_some() {
                    return Err("--version given more than once".to_string());
                }
                version = Some(value.clone());
            }
            "--date" => {
                i += 1;
                let value = argv
                    .get(i)
                    .ok_or_else(|| "--date requires a value".to_string())?;
                if date.is_some() {
                    return Err("--date given more than once".to_string());
                }
                date = Some(value.clone());
            }
            "--digest" => {
                if digest_flag {
                    return Err("--digest given more than once".to_string());
                }
                digest_flag = true;
            }
            _ if arg.starts_with('-') => {
                return Err(format!("unknown option: {arg}"));
            }
            _ => {
                if input.is_some() {
                    return Err(format!("unexpected extra argument: {arg}"));
                }
                input = Some(arg.to_string());
            }
        }
        i += 1;
    }
    let version = version.ok_or_else(|| "missing required option --version".to_string())?;
    let date = date.ok_or_else(|| "missing required option --date".to_string())?;
    if !valid_date(&date) {
        return Err(format!("invalid --date '{date}': expected YYYY-MM-DD"));
    }
    let input = input.ok_or_else(|| "missing input JSON path".to_string())?;
    Ok(Args {
        version,
        date,
        digest: digest_flag,
        input,
    })
}

fn run(args: &Args) -> Result<String, String> {
    let text = std::fs::read_to_string(&args.input)
        .map_err(|e| format!("cannot read {}: {e}", args.input))?;
    let records = parse_records(&text)?;
    let body = render(&args.version, &args.date, &records);
    if args.digest {
        Ok(digest(&body))
    } else {
        Ok(body)
    }
}

fn main() -> ExitCode {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    if argv.first().is_some_and(|a| a == "serve") {
        return runtime::serve(65536, |_, _, _| runtime::missing());
    }
    let args = match parse_args(&argv) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("error: {e}");
            return ExitCode::from(2);
        }
    };
    match run(&args) {
        Ok(output) => {
            // Body already ends with exactly one '\n'; print it verbatim so
            // stdout matches expected.md byte-for-byte. The digest gets a
            // single trailing newline of its own.
            if args.digest {
                println!("{output}");
            } else {
                let stdout = std::io::stdout();
                let mut lock = stdout.lock();
                if lock.write_all(output.as_bytes()).is_err() || lock.flush().is_err() {
                    eprintln!("error: failed to write to stdout");
                    return ExitCode::from(2);
                }
            }
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::from(2)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn sample_input() -> String {
        json!([
            {"id":"b","kind":"commit","ref":"abc1234","title":"fix: crash on empty input","author":"bob"},
            {"id":"a","kind":"pr","ref":"#12","title":"Add export feature","labels":["feature"],"author":"alice"},
            {"id":"a","kind":"pr","ref":"#99","title":"Duplicate record ignored","labels":["fix"],"author":"mallory"},
            {"id":"c","kind":"commit","ref":"def5678","title":"Docs: update readme","author":"alice"},
            {"id":"d","kind":"pr","ref":"#13","title":"Tweak internals","labels":[],"author":"carol"}
        ])
        .to_string()
    }

    #[test]
    fn full_render_is_deterministic() {
        let records = parse_records(&sample_input()).unwrap();
        let body = render("v1.0.0", "2026-11-12", &records);
        let expected = "# Release v1.0.0 (2026-11-12)\n\n## Features\n- Add export feature (#12) @alice\n\n## Fixes\n- fix: crash on empty input (abc1234) @bob\n\n## Documentation\n- Docs: update readme (def5678) @alice\n\n## Other\n- Tweak internals (#13) @carol\n\n## Contributors\n@alice, @bob, @carol\n";
        assert_eq!(body, expected);
        assert_eq!(body, render("v1.0.0", "2026-11-12", &records));
        assert!(body.ends_with('\n'));
        assert!(!body.ends_with("\n\n"));
    }

    #[test]
    fn dedup_keeps_first_occurrence() {
        let records = parse_records(&sample_input()).unwrap();
        assert_eq!(records.len(), 4);
        let a = records.iter().find(|r| r.id == "a").unwrap();
        assert_eq!(a.ref_, "#12");
        assert_eq!(a.author, "alice");
        let body = render("v1.0.0", "2026-11-12", &records);
        assert!(!body.contains("mallory"));
        assert!(!body.contains("Duplicate record ignored"));
    }

    #[test]
    fn label_priority_beats_title_prefix() {
        let input = json!([
            {"id":"1","kind":"commit","ref":"aaa","title":"fix: wrong but labeled","labels":["bug","feature"],"author":"x"},
            {"id":"2","kind":"commit","ref":"bbb","title":"feat: scoped","labels":["documentation"],"author":"y"},
            {"id":"3","kind":"commit","ref":"ccc","title":"docs: labeled fix","labels":["fix"],"author":"z"}
        ])
        .to_string();
        let records = parse_records(&input).unwrap();
        let by_id = |id: &str| records.iter().find(|r| r.id == id).unwrap();
        assert_eq!(classify(by_id("1")), Group::Feature);
        assert_eq!(classify(by_id("2")), Group::Docs);
        assert_eq!(classify(by_id("3")), Group::Fix);
    }

    #[test]
    fn title_prefix_fallback_is_case_insensitive() {
        let input = json!([
            {"id":"1","kind":"commit","ref":"a","title":"FEAT: new thing","author":"u"},
            {"id":"2","kind":"commit","ref":"b","title":"Feat(ui): scoped","author":"u"},
            {"id":"3","kind":"commit","ref":"c","title":"FIX: bug","author":"u"},
            {"id":"4","kind":"commit","ref":"d","title":"DOCS: page","author":"u"},
            {"id":"5","kind":"commit","ref":"e","title":"feat without colon","author":"u"}
        ])
        .to_string();
        let records = parse_records(&input).unwrap();
        let by_id = |id: &str| records.iter().find(|r| r.id == id).unwrap();
        assert_eq!(classify(by_id("1")), Group::Feature);
        assert_eq!(classify(by_id("2")), Group::Feature);
        assert_eq!(classify(by_id("3")), Group::Fix);
        assert_eq!(classify(by_id("4")), Group::Docs);
        assert_eq!(classify(by_id("5")), Group::Other);
    }

    #[test]
    fn feat_scope_requires_colon_immediately_after_close_paren() {
        let input = json!([
            {"id":"1","kind":"commit","ref":"a","title":"feat(ui): scoped","author":"u"},
            {"id":"2","kind":"commit","ref":"b","title":"feat(ui)junk: not a scope prefix","author":"u"},
            {"id":"3","kind":"commit","ref":"c","title":"feat(ui) : space before colon","author":"u"},
            {"id":"4","kind":"commit","ref":"d","title":"feat(ui: missing close paren","author":"u"},
            {"id":"5","kind":"commit","ref":"e","title":"feat()x: empty scope then junk","author":"u"},
            {"id":"6","kind":"commit","ref":"f","title":"feat(): empty scope is a prefix","author":"u"}
        ])
        .to_string();
        let records = parse_records(&input).unwrap();
        let by_id = |id: &str| records.iter().find(|r| r.id == id).unwrap();
        assert_eq!(classify(by_id("1")), Group::Feature);
        assert_eq!(classify(by_id("2")), Group::Other);
        assert_eq!(classify(by_id("3")), Group::Other);
        assert_eq!(classify(by_id("4")), Group::Other);
        assert_eq!(classify(by_id("5")), Group::Other);
        assert_eq!(classify(by_id("6")), Group::Feature);
    }

    #[test]
    fn group_sorting_by_id_bytes() {
        let input = json!([
            {"id":"b2","kind":"commit","ref":"r1","title":"feat: two","author":"u"},
            {"id":"b10","kind":"commit","ref":"r2","title":"feat: ten","author":"u"},
            {"id":"b1","kind":"commit","ref":"r3","title":"feat: one","author":"u"}
        ])
        .to_string();
        let records = parse_records(&input).unwrap();
        let body = render("v0", "2026-01-01", &records);
        let one = body.find("feat: one").unwrap();
        let ten = body.find("feat: ten").unwrap();
        let two = body.find("feat: two").unwrap();
        assert!(one < ten && ten < two, "byte order: b1 < b10 < b2");
    }

    #[test]
    fn empty_groups_are_omitted() {
        let input = json!([
            {"id":"1","kind":"commit","ref":"a","title":"chore: tidy","author":"u"}
        ])
        .to_string();
        let body = render("v0", "2026-01-01", &parse_records(&input).unwrap());
        assert_eq!(
            body,
            "# Release v0 (2026-01-01)\n\n## Other\n- chore: tidy (a) @u\n\n## Contributors\n@u\n"
        );
        assert!(!body.contains("## Features"));
        assert!(!body.contains("## Fixes"));
        assert!(!body.contains("## Documentation"));
    }

    #[test]
    fn empty_array_omits_contributors() {
        let body = render("v0", "2026-01-01", &parse_records("[]").unwrap());
        assert_eq!(body, "# Release v0 (2026-01-01)\n");
    }

    #[test]
    fn unicode_content_is_preserved() {
        let input = json!([
            {"id":"1","kind":"commit","ref":"a","title":"feat: 支持中文标题","author":"张三"}
        ])
        .to_string();
        let body = render("v0", "2026-01-01", &parse_records(&input).unwrap());
        assert!(body.contains("- feat: 支持中文标题 (a) @张三"));
        assert!(body.contains("@张三"));
    }

    #[test]
    fn error_reports_one_based_record_index() {
        let input = json!([
            {"id":"1","kind":"commit","ref":"a","title":"t","author":"u"},
            {"id":"2","kind":"commit","ref":"b","author":"u"}
        ])
        .to_string();
        let err = parse_records(&input).unwrap_err();
        assert!(err.contains("record 2"), "got: {err}");
        assert!(err.contains("title"), "got: {err}");
    }

    #[test]
    fn invalid_labels_type_is_rejected() {
        let input = json!([
            {"id":"1","kind":"commit","ref":"a","title":"t","labels":"fix","author":"u"}
        ])
        .to_string();
        assert!(parse_records(&input).unwrap_err().contains("record 1"));
    }

    #[test]
    fn invalid_json_is_rejected() {
        assert!(parse_records("not json").is_err());
        assert!(parse_records("{}").is_err());
    }

    #[test]
    fn digest_matches_body_bytes() {
        let records = parse_records(&sample_input()).unwrap();
        let body = render("v1.0.0", "2026-11-12", &records);
        let d = digest(&body);
        assert!(d.starts_with("sha256:"));
        assert_eq!(d.len(), "sha256:".len() + 64);
        assert!(d[7..]
            .chars()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()));
        assert_eq!(d, digest(&body));
    }

    #[test]
    fn date_validation() {
        assert!(valid_date("2026-11-12"));
        assert!(!valid_date("2026-13-01"));
        assert!(!valid_date("2026-02-30"));
        assert!(!valid_date("2026-1-12"));
        assert!(!valid_date("20261112"));
        assert!(!valid_date("2026-11-1a"));
    }

    #[test]
    fn args_parsing() {
        let argv = vec![
            "--version".to_string(),
            "v1.0.0".to_string(),
            "--date".to_string(),
            "2026-11-12".to_string(),
            "--digest".to_string(),
            "input.json".to_string(),
        ];
        let args = parse_args(&argv).unwrap();
        assert_eq!(args.version, "v1.0.0");
        assert_eq!(args.date, "2026-11-12");
        assert!(args.digest);
        assert_eq!(args.input, "input.json");
        assert!(parse_args(&["--date".into(), "2026-11-12".into(), "x.json".into()]).is_err());
        assert!(parse_args(&["--version".into(), "v1".into(), "x.json".into()]).is_err());
        assert!(
            parse_args(&[
                "--version".into(),
                "v1".into(),
                "--date".into(),
                "bad".into(),
                "x.json".into()
            ])
            .is_err()
        );
        assert!(
            parse_args(&[
                "--version".into(),
                "v1".into(),
                "--date".into(),
                "2026-11-12".into(),
                "a.json".into(),
                "b.json".into()
            ])
            .is_err()
        );
    }
}
