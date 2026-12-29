use regex::Captures;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const MASK: &str = "[REDACTED_SECRET]";
#[derive(Default, Serialize, Deserialize)]
pub struct Redactions {
    pub count: usize,
    pub categories: BTreeMap<String, usize>,
}

fn identifier(s: &str) -> bool {
    (matches!(s.len(), 40 | 64) && s.bytes().all(|b| b.is_ascii_hexdigit()))
        || pattern!(r"(?i)^[0-9a-f]{8}-(?:[0-9a-f]{4}-){3}[0-9a-f]{12}$").is_match(s)
}
fn entropy(s: &str) -> f64 {
    let mut freq = [0u32; 256];
    for b in s.bytes() {
        freq[b as usize] += 1;
    }
    freq.into_iter()
        .filter(|n| *n > 0)
        .map(|n| {
            let p = n as f64 / s.len() as f64;
            -p * p.log2()
        })
        .sum()
}
impl Redactions {
    pub fn high_confidence(&self) -> usize {
        ["private_key", "token"]
            .iter()
            .filter_map(|k| self.categories.get(*k))
            .sum()
    }
    fn mark(&mut self, category: &str) -> String {
        self.count += 1;
        *self.categories.entry(category.into()).or_default() += 1;
        MASK.into()
    }
    pub fn clean(&mut self, text: &str) -> String {
        let pem = pattern!(r"(?s)-----BEGIN [A-Z0-9 ]*PRIVATE KEY-----.*?(?:-----END [A-Z0-9 ]*PRIVATE KEY-----|\z)")
            .replace_all(text,|_:&Captures<'_>|self.mark("private_key"));
        let known = pattern!(r"(?:gh[pousr]_|github_pat_|sk-(?:proj-)?|xox[baprs]-|AKIA|ASIA|AIza|glpat-)[A-Za-z0-9_-]{8,}|eyJ[\w-]+\.eyJ[\w-]+\.[\w-]+")
            .replace_all(&pem,|_:&Captures<'_>|self.mark("token"));
        let assign = pattern!(
            r#"(?ix)
            (\b(?:[\w.-]*(?:token|password|passwd|secret|api[_-]?key|access[_-]?key|private[_-]?key)|authorization|key)["']?\s*[:=]\s*(?:bearer\s+)?|\bbearer\s+)
            ("[^"\n]+"|'[^'\n]+'|[^\s"'`;,}\]]{4,})"#
        ).replace_all(&known, |c: &Captures<'_>| {
            let secret=c[2].trim_matches(['"', '\'']);
            if identifier(secret) || secret.starts_with("[REDACTED_SECRET") || matches!(secret,"true"|"false"|"null"|"None"|"String"|"&str"|"&str)") {
                return c[0].to_owned()
            }
            format!("{}{}", &c[1], self.mark("credential"))
        });
        pattern!(r"[A-Za-z0-9_+/-]{24,}={0,2}")
            .replace_all(&assign, |c: &Captures<'_>| {
                let s = &c[0];
                if identifier(s) {
                    return s.to_owned();
                }
                // Preserve the directory structure when a filename itself is a token.
                if s.contains('/') && !s.contains('+') && !s.ends_with('=') {
                    return s
                        .split('/')
                        .map(|part| self.entropy_filter(part))
                        .collect::<Vec<_>>()
                        .join("/");
                }
                self.entropy_filter(s)
            })
            .into_owned()
    }

    fn entropy_filter(&mut self, s: &str) -> String {
        if s.len() < 24 || identifier(s) {
            return s.to_owned();
        }
        let hex = s.bytes().all(|b| b.is_ascii_hexdigit());
        let mixed =
            s.bytes().any(|b| b.is_ascii_lowercase()) && s.bytes().any(|b| b.is_ascii_uppercase());
        let digits = s.bytes().any(|b| b.is_ascii_digit());
        if ((mixed || hex) && digits || mixed && s.len() >= 32 && !s.contains('_'))
            && entropy(s) >= if hex { 3.5 } else { 4.1 }
        {
            self.mark("high_entropy")
        } else {
            s.to_owned()
        }
    }
}
