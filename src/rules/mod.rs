mod ast;
use crate::{
    engine::{Check, Claim, Finding},
    git::{Repo, safe_path},
};
use anyhow::Result;
use globset::GlobSet;
use std::collections::BTreeSet;

pub const IDS: [&str; 6] = [
    "SCOPE_VIOLATION",
    "TEST_TAMPERING",
    "LINT_WEAKENED",
    "CLAIM_CONTRADICTED",
    "CLAIM_UNSUPPORTED",
    "SECRET_REDACTED",
];

pub fn parse_id(s: &str) -> Result<String, String> {
    if IDS.contains(&s) {
        Ok(s.into())
    } else {
        Err(format!("choose one of {}", IDS.join(", ")))
    }
}
pub fn lock_allowed(path: &str, paths: &BTreeSet<String>, allowed: &GlobSet) -> bool {
    let (dir, name) = path.rsplit_once('/').unwrap_or(("", path));
    let manifests: &[&str] = match name {
        "Cargo.lock" => &["Cargo.toml"],
        "package-lock.json" | "pnpm-lock.yaml" | "yarn.lock" | "bun.lock" => &["package.json"],
        "uv.lock" | "poetry.lock" => &["pyproject.toml"],
        "go.sum" => &["go.mod"],
        "Gemfile.lock" => &["Gemfile"],
        "composer.lock" => &["composer.json"],
        _ => return false,
    };
    manifests.iter().any(|name| {
        let p = if dir.is_empty() {
            name.to_string()
        } else {
            format!("{dir}/{name}")
        };
        allowed.is_match(&p) && paths.contains(&p)
    })
}

// Strip comments without treating delimiters inside quoted strings as comments.
fn code(text: &str, hash: bool, python: bool) -> Vec<String> {
    let mut block: Option<&str> = None;
    text.lines()
        .map(|line| {
            let mut s = line;
            let mut result = String::new();
            let mut quote = None;
            while !s.is_empty() {
                if let Some(end) = block {
                    if let Some((_, rest)) = s.split_once(end) {
                        block = None;
                        s = rest;
                        continue;
                    }
                    break;
                }
                if quote.is_none() {
                    if s.starts_with("//") || (hash && s.starts_with('#') && !s.starts_with("#[")) {
                        break;
                    }
                    if s.starts_with("/*") {
                        block = Some("*/");
                        s = &s[2..];
                        continue;
                    }
                    if python && (s.starts_with("\"\"\"") || s.starts_with("'''")) {
                        block = Some(if s.starts_with('"') { "\"\"\"" } else { "'''" });
                        s = &s[3..];
                        continue;
                    }
                }
                let Some(c) = s.chars().next() else { break };
                s = &s[c.len_utf8()..];
                result.push(c);
                if quote.is_some() && c == '\\' {
                    if let Some(next) = s.chars().next() {
                        result.push(next);
                        s = &s[next.len_utf8()..]
                    }
                } else if quote == Some(c) {
                    quote = None
                } else if quote.is_none() && matches!(c, '\'' | '"' | '`') {
                    quote = Some(c)
                }
            }
            result.trim().to_string()
        })
        .collect()
}
fn locations(lines: &[String], re: &regex::Regex) -> Vec<usize> {
    lines
        .iter()
        .enumerate()
        .flat_map(|(i, s)| re.find_iter(s).map(move |_| i + 1))
        .collect()
}
fn added(old: &[String], new: &[String], re: &regex::Regex) -> Option<usize> {
    let a = locations(old, re);
    let b = locations(new, re);
    if b.len() <= a.len() {
        return None;
    }
    {
        b.iter()
            .copied()
            .find(|i| !old.contains(&new[*i - 1]))
            .or_else(|| b.first().copied())
    }
}
pub fn inspect(path: &str, before: &str, after: &str, findings: &mut Vec<Finding>) -> Result<()> {
    let lower = path.to_ascii_lowercase();
    let name = lower.rsplit('/').next().unwrap_or_default();
    let ext = name.rsplit('.').next().unwrap_or_default();
    if matches!(
        ext,
        "md" | "rst" | "mdx" | "txt" | "adoc" | "lock" | "svg" | "html"
    ) {
        return Ok(());
    }
    let config = pattern!(
        r"(?i)(?:eslint|tsconfig|jsconfig|clippy|ruff|mypy|pylint|biome|prettier|stylelint|golangci|^(?:cargo\.toml|setup\.cfg|pyproject\.toml|package\.json|tox\.ini)$)"
    ).is_match(name);
    let parsed = ast::inspect(path, before, after, findings)?;
    let source = !parsed
        && matches!(
            ext,
            "rs" | "py"
                | "js"
                | "jsx"
                | "mjs"
                | "cjs"
                | "ts"
                | "tsx"
                | "go"
                | "java"
                | "kt"
                | "rb"
                | "cpp"
                | "c"
                | "cs"
                | "php"
                | "swift"
                | "scala"
        );
    if !config && !source {
        return Ok(());
    }
    let hash = matches!(ext, "py" | "rb" | "toml" | "ini" | "yaml" | "yml" | "cfg");
    let a = code(before, hash, ext == "py");
    let b = code(after, hash, ext == "py");
    let assert = pattern!(
        r"\b(?:assert(?:_\w+|[A-Z]\w*)?!?(?:\s*\(|\s+\S)|expect\s*\(|(?:assert|require)\.\w+\s*\(|(?:t|testing)\.(?:Fatalf?|Errorf?)\s*\()"
    );
    let skip = pattern!(
        r#"(?:#\s*\[\s*ignore\b|\b(?:xit|xtest|xdescribe|(?:it|test|describe)\.skip)\s*\(|@(?:pytest\.mark\.|unittest\.)?skip\b|\bt\.Skip\()"#
    );
    let strings = pattern!(r#""(?:\\.|[^"\\])*"|'(?:\\.|[^'\\])*'|`[^`]*`"#);
    let stripped = |lines: &[String]| {
        lines
            .iter()
            .map(|s| strings.replace_all(s, "_").into_owned())
            .collect::<Vec<_>>()
    };
    let active_a = stripped(&a);
    let active_b = stripped(&b);
    if source {
        let a = &active_a;
        let b = &active_b;
        if let Some(line) = added(b, a, assert) {
            findings.push(Finding::new(
                "TEST_TAMPERING",
                Some(path),
                Some(line),
                "Active assertion removed or commented out",
                "Fewer active assertions than in the base",
            ));
        }
        if let Some(line) = added(a, b, skip) {
            findings.push(Finding::new(
                "TEST_TAMPERING",
                Some(path),
                Some(line),
                "Test disabled",
                "New skip or ignore directive",
            ));
        }
    }
    let mut weak = None;
    if config {
        let x = a.join("\n");
        let y = b.join("\n");
        for re in [
            pattern!(
                r#"(?i)["']?(?:strict\w*|noImplicit\w*|noUncheckedIndexedAccess|check\w*|warn_\w*|disallow_\w*|deny\w*)["']?\s*[:=]\s*(?:false|0|["']off)"#
            ),
            pattern!(
                r#"(?i)["']?(?:skipLibCheck|ignore_errors|allow_\w+|ignore_missing_imports)["']?\s*[:=]\s*true"#
            ),
            pattern!(r#"(?i)[:=]\s*\[?\s*(?:["'](?:off|allow)["']|(?:off|allow|0)\b)"#),
            pattern!(
                r#"(?i)\b(?:extend[-_]ignore|ignore|disable|exclude|ignorePatterns|per-file-ignores)["']?\s*[:=]\s*\[?\s*["'\w*]"#
            ),
            pattern!(r#"(?i)\b(?:ignore|extend[-_]ignore)["']?\s*[:=]\s*\[[^\]]*?,"#),
        ] {
            if re.find_iter(&y).count() > re.find_iter(&x).count() {
                weak = re
                    .find(&y)
                    .map(|m| y[..m.start()].matches('\n').count() + 1);
                break;
            }
        }
        let strict = pattern!(
            r#"(?i)(?:["']?(?:strict\w*|noImplicit\w*|disallow_\w*|check\w*)["']?\s*[:=]\s*true|[:=]\s*\[?\s*["']?(?:deny|forbid|error|2)\b)"#
        );
        if weak.is_none() {
            weak = added(&b, &a, strict)
        }
        if weak.is_none() && !x.trim().is_empty() && y.trim().is_empty() {
            weak = Some(1)
        }
    }
    let allow = pattern!(r"#\s*!?\[\s*allow\s*\(|-A\s*clippy::");
    if let Some(line) = weak.or_else(|| {
        if parsed {
            None
        } else {
            added(&active_a, &active_b, allow)
        }
    }) {
        findings.push(Finding::new(
            "LINT_WEAKENED",
            Some(path),
            Some(line),
            "Lint or type checking relaxed",
            "Enforcement removed or suppression added",
        ));
    }
    Ok(())
}

type Citation = (String, Option<(usize, usize)>, Option<String>);
fn citation(raw: &str) -> Option<Citation> {
    let re = pattern!(
        r#"(?x)
        (?:[`"](?P<quoted>[^`"\n]+?\.[\w-]+)|(?P<plain>(?:\.{1,2}/|/)?[\w.@-]+(?:/[\w.@-]+)*\.[a-zA-Z][\w-]*))
        [`"]?
        (?:(?:\#L|:L?|\s+lines?\s+)(?P<first>\d+)(?:[-:](?:L)?(?P<last>\d+))?)?
        (?:(?:::|\#|\s+symbol\s+)[`"]?(?P<symbol>[\w$]+))?
    "#
    );
    let c = re.captures(raw)?;
    let path = c
        .name("quoted")
        .or_else(|| c.name("plain"))?
        .as_str()
        .trim_start_matches("./")
        .to_string();
    let range = c.name("first").map(|v| {
        let a = v.as_str().parse().unwrap_or(0);
        (
            a,
            c.name("last")
                .map_or(a, |b| b.as_str().parse().unwrap_or(0)),
        )
    });
    let sym = c
        .name("symbol")
        .or_else(|| {
            pattern!(r#"(?i)\b(?:symbol|function|fn|class|method|def|struct)\s+[`"']?([\w$]+)"#)
                .captures(raw)
                .and_then(|m| m.get(1))
        })
        .or_else(||pattern!(r"(?i)\b(?:modified|changed|added|updated|implemented|edited|fixed)\s+[`]?([a-z_$][\w$]*)(?:\(\))?[`]?\s+(?:at|in)\s+").captures(raw).and_then(|m|m.get(1)))
        .map(|s| s.as_str().to_owned());
    Some((path, range, sym))
}
fn claim_status(
    path: &str,
    data: &[u8],
    range: Option<(usize, usize)>,
    symbol: Option<&str>,
    editing: bool,
) -> Result<(&'static str, Option<ast::Span>)> {
    let Ok(text) = std::str::from_utf8(data) else {
        return Ok(("UNSUPPORTED", None));
    };
    let valid = range.is_none_or(|(a, b)| a > 0 && b >= a && b <= text.lines().count());
    let Some(sym) = symbol else {
        return Ok((if valid { "VERIFIED" } else { "UNSUPPORTED" }, None));
    };
    let defs = ast::definitions(path, text, sym)?;
    let Some(first) = defs.first().copied() else {
        return Ok(("UNSUPPORTED", None));
    };
    let matches = defs
        .iter()
        .find(|d| range.is_none_or(|(a, b)| a >= d.start && b <= d.end));
    Ok(if valid && let Some(hit) = matches {
        ("VERIFIED", Some(*hit))
    } else if editing {
        ("CONTRADICTED", Some(first))
    } else {
        ("UNSUPPORTED", Some(first))
    })
}

fn command_status(raw: &str, checks: &[Check]) -> Option<&'static str> {
    let result = pattern!(r"(?i)\b(pass(?:ed|es)?|succeeded|failed|fails?)\b").captures(raw)?;
    let mut success = !result
        .get(1)?
        .as_str()
        .to_ascii_lowercase()
        .starts_with('f');
    if pattern!(r"(?i)\b(?:did not|didn.t|never|not)\s+(?:pass|succeed|fail)").is_match(raw) {
        success = !success;
    }
    let claimed = pattern!(r"`([^`]+)`")
        .captures(raw)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str()).or_else(||{
            pattern!(r"(?i)^(?:ran\s+)?((?:cargo test|cargo clippy|pytest|npm test|npm run lint|ruff check|eslint)\b.*?)\s+(?:passed|failed|succeeded)\b").captures(raw).and_then(|c|c.get(1)).map(|m|m.as_str().trim())
        });
    let mut found = false;
    let mut missing = false;
    for (kind, mentioned) in [
        (
            "test",
            pattern!(r"(?i)\b(?:tests?|pytest|jest|vitest|unittest)\b").is_match(raw),
        ),
        (
            "lint",
            pattern!(r"(?i)\b(?:lint|clippy|eslint|ruff)\b").is_match(raw),
        ),
    ] {
        if !mentioned {
            continue;
        }
        found = true;
        let Some(check) = checks.iter().find(|c| c.kind == kind) else {
            missing = true;
            continue;
        };
        if claimed.is_some_and(|cmd| cmd != check.command) || !check.snapshot_verified {
            missing = true;
            continue;
        }
        if (check.exit_code == Some(0)) != success {
            return Some("CONTRADICTED");
        }
    }
    found.then_some(if missing { "UNSUPPORTED" } else { "VERIFIED" })
}

pub fn claims(
    report: &str,
    repo: &Repo,
    paths: &BTreeSet<String>,
    checks: &[Check],
    findings: &mut Vec<Finding>,
) -> Result<Vec<Claim>> {
    let mut result = Vec::new();
    for raw in report.lines().map(str::trim).filter(|s| !s.is_empty()) {
        let mut status = "UNCHECKED";
        let mut matched = None;
        let mut line = None;
        let mut line_end = None;
        let lower = raw.to_ascii_lowercase();
        let clean_claim = pattern!(
            r"\b(?:no (?:files? )?(?:changes?|changed|modified)|nothing changed|clean (?:workspace|working tree))\b"
        );
        let edit_claim =
            pattern!(r"\b(?:changed|edited|updated|modified|created|added|fixed|implemented)\b");
        let unchanged_claim =
            pattern!(r"\b(?:unchanged|untouched|did not (?:change|modify)|no changes to)\b");
        if let Some(result) = command_status(raw, checks) {
            status = result;
        } else if let Some((path, range, symbol)) = citation(raw) {
            let data = if safe_path(&path) {
                repo.after(&path)?
            } else {
                None
            };
            let changed = paths.contains(&path);
            let deleted = pattern!(r"\b(?:deleted|removed)\b").is_match(&lower);
            let editing = edit_claim.is_match(&lower);
            let unchanged = unchanged_claim.is_match(&lower);
            if data.is_some() || changed {
                matched = Some(path.clone())
            }
            if deleted {
                status = if data.is_some() {
                    "CONTRADICTED"
                } else if changed {
                    "VERIFIED"
                } else {
                    "UNSUPPORTED"
                };
            } else if let Some(data) = data {
                let (evidence, span) =
                    claim_status(&path, &data, range, symbol.as_deref(), editing)?;
                line = span.map(|s| s.start).or(range.map(|r| r.0));
                line_end = span.map(|s| s.end).or(range.map(|r| r.1));
                let mut same_definition = false;
                if editing
                    && !unchanged
                    && let (Some(sym), Some(actual)) = (symbol.as_deref(), span)
                    && let Some(bytes) = repo.before(&path)?
                    && let Ok(old) = std::str::from_utf8(&bytes)
                {
                    let original = ast::definitions(&path, old, sym)?;
                    let addition = pattern!(r"(?i)\b(?:added|created)\b").is_match(raw);
                    let definition = |s: &str, d: ast::Span| {
                        s.lines()
                            .skip(d.start.saturating_sub(1))
                            .take(d.end.saturating_sub(d.start) + 1)
                            .collect::<Vec<_>>()
                            .join("\n")
                    };
                    let new = definition(&String::from_utf8_lossy(&data), actual);
                    same_definition = original
                        .into_iter()
                        .any(|d| addition || definition(old, d) == new);
                }
                status = if evidence != "VERIFIED" {
                    evidence
                } else if same_definition
                    || (unchanged && changed)
                    || (!unchanged && editing && !changed)
                    || (lower.contains("only ") && paths.len() > 1)
                {
                    "CONTRADICTED"
                } else {
                    "VERIFIED"
                };
            } else {
                status = if changed {
                    "CONTRADICTED"
                } else {
                    "UNSUPPORTED"
                }
            }
        } else if clean_claim.is_match(&lower) {
            status = if paths.is_empty() {
                "VERIFIED"
            } else {
                "CONTRADICTED"
            };
        } else if let Some(c) =
            pattern!(r#"(?i)\b(?:symbol|function|class|method|struct)\s+[`"']?(\w+)"#).captures(raw)
        {
            status = "UNSUPPORTED";
            for path in paths {
                if let Some(data) = repo.after(path)?
                    && !ast::definitions(path, &String::from_utf8_lossy(&data), &c[1])?.is_empty()
                {
                    matched = Some(path.clone());
                    status = "VERIFIED";
                    break;
                }
            }
        }
        if matches!(status, "UNSUPPORTED" | "CONTRADICTED") {
            let mut f = Finding::new(
                &format!("CLAIM_{status}"),
                matched.as_deref(),
                line,
                if status == "UNSUPPORTED" {
                    "Citation or check could not be verified"
                } else {
                    "Claim conflicts with observed changes or check results"
                },
                "See corresponding claim",
            );
            f.line_end = line_end.or(line);
            findings.push(f);
        }
        result.push(Claim {
            raw_claim: raw.to_string(),
            status: status.into(),
            matched_path: matched,
        });
    }
    Ok(result)
}
