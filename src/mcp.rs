use crate::{Verify, engine, rules, store::Store};
use anyhow::Result;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    io::{self, BufRead, Write},
    path::Path,
};

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Input {
    scope: Vec<String>,
    agent_report: Option<String>,
    ignore_rule: Vec<String>,
}

fn error(id: &Value, code: i32, message: &str) -> Value {
    json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message}})
}
fn respond(req: Value, cwd: &Path, db: &Store) -> Option<Value> {
    let clean_id = req["id"]
        .as_str()
        .map(|s| Value::String(crate::redact::Redactions::default().clean(s)));
    let id = clean_id.as_ref().unwrap_or(&req["id"]);
    let method = req["method"].as_str();
    if req["jsonrpc"] != "2.0"
        || method.is_none()
        || !(id.is_number() || id.is_string() || id.is_null())
    {
        return Some(error(&Value::Null, -32600, "Invalid request"));
    }
    req.get("id")?;
    let params = &req["params"];
    if req.get("params").is_some() && !params.is_object() {
        return Some(error(id, -32602, "Expected named parameters"));
    }
    let result = match method? {
        "initialize" => {
            if params
                .get("protocolVersion")
                .is_some_and(|v| !v.is_string())
            {
                return Some(error(id, -32602, "Invalid protocol version"));
            }
            let version = params["protocolVersion"]
                .as_str()
                .filter(|v| {
                    matches!(
                        *v,
                        "2024-11-05" | "2025-03-26" | "2025-06-18" | "2025-11-25"
                    )
                })
                .unwrap_or("2025-11-25");
            json!({"protocolVersion":version,"capabilities":{"tools":{"listChanged":false}},
                "serverInfo":{"name":"tracediff","version":env!("CARGO_PKG_VERSION")}})
        }
        "ping" => json!({}),
        "tools/list" => json!({"tools":[{"name":"tracediff_verify",
        "description":"Inspect the current Git worktree and record a redacted local receipt. No test commands are run.",
        "inputSchema":{"type":"object","additionalProperties":false,"properties":{
            "scope":{"type":"array","items":{"type":"string"}},
            "agent_report":{"type":"string","description":"Inline report text, one claim per line"},
            "ignore_rule":{"type":"array","items":{"type":"string","enum":rules::IDS}}
        }}}]}),
        "tools/call" if params["name"] == "tracediff_verify" => {
            let args = params
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));
            let Ok(input) = serde_json::from_value::<Input>(args) else {
                return Some(error(id, -32602, "Invalid arguments"));
            };
            if input
                .ignore_rule
                .iter()
                .any(|r| rules::parse_id(r).is_err())
            {
                return Some(error(id, -32602, "Invalid rule"));
            }
            let opts = Verify {
                scope: input.scope,
                ignore_rule: input.ignore_rule,
                ..Verify::default()
            };
            match engine::verify(cwd, &opts, input.agent_report.as_deref(), db) {
                Ok(r) => {
                    json!({"content":[{"type":"text","text":json!(r).to_string()}],"isError":false})
                }
                Err(_) => {
                    json!({"content":[{"type":"text","text":"Verification failed. Check worktree, scope and database."}],"isError":true})
                }
            }
        }
        "tools/call" => return Some(error(id, -32602, "Unknown tool")),
        _ => return Some(error(id, -32601, "Method not found")),
    };
    Some(json!({"jsonrpc":"2.0","id":id,"result":result}))
}
pub fn serve(cwd: &Path, db: &Store) -> Result<u8> {
    let mut stdout = io::stdout().lock();
    for line in io::stdin().lock().split(b'\n') {
        let line = line?;
        if line.iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        let response = match serde_json::from_slice(&line) {
            Ok(req) => respond(req, cwd, db),
            Err(_) => Some(error(&Value::Null, -32700, "Parse error")),
        };
        if let Some(msg) = response {
            writeln!(stdout, "{msg}")?;
            stdout.flush()?;
        }
    }
    Ok(0)
}
