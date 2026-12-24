//! Lists the models the installed Codex CLI offers, through a short-lived
//! `codex app-server` on stdio (`initialize`, then paged `model/list`). The
//! listing comes from the same program and Codex home a launch would use, so a
//! newly released model appears without a CCCC update.
use crate::{OwnedProcessTree, command_output::OwnedChild};
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::HashSet;
use std::io;
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};

const PAGE_LIMIT: u64 = 100;
const MAX_PAGES: usize = 20;
const MAX_LINE_BYTES: usize = 4 * 1024 * 1024;
const LISTING_TIMEOUT: Duration = Duration::from_secs(20);

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CodexReasoningEffort {
    pub value: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub description: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CodexModel {
    pub id: String,
    pub label: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub description: String,
    pub is_default: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub default_effort: String,
    pub efforts: Vec<CodexReasoningEffort>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CodexModelListing {
    pub models: Vec<CodexModel>,
    /// False when a page or row was unreadable or the page cap cut the list short.
    pub complete: bool,
}

/// Run `program app-server` in `cwd` and list its visible models.
pub async fn list_codex_models(program: &Path, cwd: &Path) -> io::Result<CodexModelListing> {
    let mut command = crate::background_command(program);
    command
        .arg("app-server")
        .current_dir(cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let (child, tree) = OwnedProcessTree::spawn(&mut command)?;
    let mut owned = OwnedChild { child, tree };
    let input = tokio::process::ChildStdin::from_std(
        owned
            .child
            .stdin
            .take()
            .ok_or_else(|| io::Error::other("Missing Codex app-server input"))?,
    )?;
    let output = tokio::process::ChildStdout::from_std(
        owned
            .child
            .stdout
            .take()
            .ok_or_else(|| io::Error::other("Missing Codex app-server output"))?,
    )?;
    let mut session = Session {
        input,
        output: BufReader::new(output),
        next_id: 1,
    };
    let listing = tokio::time::timeout(LISTING_TIMEOUT, session.list())
        .await
        .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "Codex model listing timed out"))?;
    // Dropping `owned` terminates the app-server and anything it started.
    drop(session);
    drop(owned);
    listing
}

struct Session {
    input: tokio::process::ChildStdin,
    output: BufReader<tokio::process::ChildStdout>,
    next_id: u64,
}

impl Session {
    async fn list(&mut self) -> io::Result<CodexModelListing> {
        self.request(
            "initialize",
            json!({"clientInfo":{"name":"cccc-model-list","title":"CCCC","version":env!("CARGO_PKG_VERSION")}}),
        )
        .await?;
        self.write(&json!({"method":"initialized"})).await?;
        let mut models = Vec::new();
        let mut seen = HashSet::new();
        let mut complete = true;
        let mut cursor: Option<String> = None;
        let mut pages = 0;
        loop {
            let mut params = json!({"limit":PAGE_LIMIT,"includeHidden":false});
            if let Some(cursor) = &cursor {
                params["cursor"] = json!(cursor);
            }
            let page = self.request("model/list", params).await?;
            let (rows, next, page_complete) = read_page(&page);
            complete &= page_complete;
            for model in rows {
                if seen.insert(model.id.clone()) {
                    models.push(model);
                }
            }
            pages += 1;
            cursor = next;
            if cursor.is_none() {
                break;
            }
            if pages >= MAX_PAGES {
                complete = false;
                break;
            }
        }
        Ok(CodexModelListing { models, complete })
    }

    async fn write(&mut self, message: &Value) -> io::Result<()> {
        let mut line = serde_json::to_vec(message)?;
        line.push(b'\n');
        self.input.write_all(&line).await?;
        self.input.flush().await
    }

    async fn request(&mut self, method: &str, params: Value) -> io::Result<Value> {
        let id = self.next_id;
        self.next_id += 1;
        self.write(&json!({"id":id,"method":method,"params":params}))
            .await?;
        let mut line = Vec::new();
        loop {
            line.clear();
            let read = (&mut self.output)
                .take(MAX_LINE_BYTES as u64 + 1)
                .read_until(b'\n', &mut line)
                .await?;
            if read == 0 {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "Codex app-server closed",
                ));
            }
            if line.len() > MAX_LINE_BYTES {
                return Err(invalid_response());
            }
            let Ok(message) = serde_json::from_slice::<Value>(&line) else {
                continue;
            };
            if message.get("id") != Some(&json!(id)) {
                // Notifications and server requests are not part of a listing.
                continue;
            }
            if message.get("error").is_some_and(|error| !error.is_null()) {
                // Provider error text can quote local data; do not forward it.
                return Err(io::Error::other("Codex app-server rejected the request"));
            }
            return message.get("result").cloned().ok_or_else(invalid_response);
        }
    }
}

fn invalid_response() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        "Invalid Codex app-server response",
    )
}

fn text(value: Option<&Value>) -> String {
    value
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default()
        .to_owned()
}

/// One `model/list` page: its visible models, the next cursor, and whether
/// every row was readable.
fn read_page(page: &Value) -> (Vec<CodexModel>, Option<String>, bool) {
    let mut complete = true;
    let rows = match page.get("data").and_then(Value::as_array) {
        Some(rows) => rows.as_slice(),
        None => {
            complete = false;
            &[]
        }
    };
    let mut models = Vec::new();
    for row in rows {
        if row.get("hidden").and_then(Value::as_bool) == Some(true) {
            continue;
        }
        match read_model(row) {
            Some(model) => models.push(model),
            None => complete = false,
        }
    }
    let next = match page.get("nextCursor") {
        None | Some(Value::Null) => None,
        Some(Value::String(cursor)) if !cursor.trim().is_empty() => Some(cursor.clone()),
        Some(_) => {
            complete = false;
            None
        }
    };
    (models, next, complete)
}

fn read_model(row: &Value) -> Option<CodexModel> {
    let id = Some(text(row.get("model")))
        .filter(|id| !id.is_empty())
        .unwrap_or_else(|| text(row.get("id")));
    if id.is_empty() {
        return None;
    }
    let label = Some(text(row.get("displayName")))
        .filter(|label| !label.is_empty())
        .unwrap_or_else(|| id.clone());
    let efforts = row
        .get("supportedReasoningEfforts")
        .and_then(Value::as_array)
        .map(|efforts| {
            efforts
                .iter()
                .filter_map(|effort| {
                    let value = text(effort.get("reasoningEffort"));
                    (!value.is_empty()).then(|| CodexReasoningEffort {
                        value,
                        description: text(effort.get("description")),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    Some(CodexModel {
        id,
        label,
        description: text(row.get("description")),
        is_default: row.get("isDefault").and_then(Value::as_bool) == Some(true),
        default_effort: text(row.get("defaultReasoningEffort")),
        efforts,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_visible_models_with_their_reasoning_efforts() {
        let page = json!({
            "data": [
                {
                    "id": "gpt-6.3-astra",
                    "model": "gpt-6.3-astra",
                    "displayName": "GPT-6.3-Astra",
                    "description": "Latest",
                    "isDefault": true,
                    "defaultReasoningEffort": "medium",
                    "supportedReasoningEfforts": [
                        {"reasoningEffort": "low", "description": "Fast"},
                        {"reasoningEffort": "medium"},
                        {"reasoningEffort": ""}
                    ]
                },
                {"id": "internal", "hidden": true},
                {"model": "gpt-6-luna"}
            ],
            "nextCursor": "next"
        });
        let (models, next, complete) = read_page(&page);
        assert!(complete);
        assert_eq!(next.as_deref(), Some("next"));
        assert_eq!(models.len(), 2);
        assert_eq!(models[0].label, "GPT-6.3-Astra");
        assert!(models[0].is_default);
        assert_eq!(models[0].default_effort, "medium");
        assert_eq!(
            models[0]
                .efforts
                .iter()
                .map(|effort| effort.value.as_str())
                .collect::<Vec<_>>(),
            ["low", "medium"]
        );
        assert_eq!(models[1].id, "gpt-6-luna");
        assert_eq!(models[1].label, "gpt-6-luna");
        assert!(models[1].efforts.is_empty());
    }

    #[test]
    fn marks_a_malformed_page_incomplete() {
        let (models, next, complete) = read_page(&json!({"data": [{"displayName": "No id"}]}));
        assert!(models.is_empty());
        assert!(next.is_none());
        assert!(!complete);
        let (_, next, complete) = read_page(&json!({"nextCursor": 7}));
        assert!(next.is_none());
        assert!(!complete);
    }
}

#[cfg(test)]
mod installed_codex {
    /// Run with `--ignored` on a machine with Codex installed.
    #[tokio::test]
    #[ignore = "starts the installed Codex CLI"]
    async fn lists_models_from_the_installed_codex() {
        let program = crate::resolve_executable_in_path("codex", None).expect("codex on PATH");
        let listing = super::list_codex_models(&program, &std::env::temp_dir())
            .await
            .expect("listing");
        assert!(listing.complete);
        assert!(listing.models.iter().any(|model| model.is_default));
        eprintln!("{listing:?}");
    }
}
