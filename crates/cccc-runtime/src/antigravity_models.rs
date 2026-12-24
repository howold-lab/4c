//! Lists the models the installed Antigravity CLI offers, through `agy models`.
//! Each line is `<model id>\t<display name>`; a reasoning level is part of the
//! model ID, so Antigravity models carry no separate efforts.
use crate::{CodexModel, CodexModelListing};
use std::io;
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

const LISTING_TIMEOUT: Duration = Duration::from_secs(20);
const OUTPUT_LIMIT: usize = 1024 * 1024;

/// Run `program models` in `cwd` and list the models it prints.
pub async fn list_antigravity_models(program: &Path, cwd: &Path) -> io::Result<CodexModelListing> {
    let mut command = crate::background_command(program);
    command.arg("models").current_dir(cwd).stdin(Stdio::null());
    let output = crate::capture_command(&mut command, None, LISTING_TIMEOUT, OUTPUT_LIMIT).await?;
    if !output.status.success() {
        // Its error text can quote account details; do not forward it.
        return Err(io::Error::other("Antigravity could not list its models"));
    }
    let mut listing = read_listing(&String::from_utf8_lossy(&output.stdout));
    listing.complete &= !output.stdout_truncated;
    Ok(listing)
}

fn read_listing(stdout: &str) -> CodexModelListing {
    let mut models: Vec<CodexModel> = Vec::new();
    let mut complete = true;
    for line in stdout.lines() {
        // Progress text such as "Fetching available models..." has no tab.
        let Some((id, label)) = line.split_once('\t') else {
            continue;
        };
        let id = id.trim();
        if id.is_empty() || id.chars().any(char::is_whitespace) {
            complete = false;
            continue;
        }
        if models.iter().any(|model| model.id == id) {
            continue;
        }
        let label = label.trim();
        models.push(CodexModel {
            id: id.to_owned(),
            label: if label.is_empty() { id } else { label }.to_owned(),
            description: String::new(),
            is_default: false,
            default_effort: String::new(),
            efforts: Vec::new(),
        });
    }
    CodexModelListing { models, complete }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_tab_separated_models_and_skips_progress_text() {
        let listing = read_listing(
            "Fetching available models...\n\
             gemini-4-neon-high\tGemini 4 Neon (High)\n\
             claude-opus-5-5-low\tClaude Opus 5.5 (Low)\n\
             gemini-4-neon-high\tDuplicate\n\
             bare-id\t\n",
        );
        assert!(listing.complete);
        let rows = listing
            .models
            .iter()
            .map(|model| (model.id.as_str(), model.label.as_str()))
            .collect::<Vec<_>>();
        assert_eq!(
            rows,
            [
                ("gemini-4-neon-high", "Gemini 4 Neon (High)"),
                ("claude-opus-5-5-low", "Claude Opus 5.5 (Low)"),
                ("bare-id", "bare-id"),
            ]
        );
    }

    #[test]
    fn marks_an_unreadable_row_incomplete() {
        let listing = read_listing("two words\tLabel\n");
        assert!(listing.models.is_empty());
        assert!(!listing.complete);
    }
}

#[cfg(test)]
mod installed_antigravity {
    /// Run with `--ignored` on a machine with a signed-in Antigravity CLI.
    #[tokio::test]
    #[ignore = "starts the installed Antigravity CLI"]
    async fn lists_models_from_the_installed_agy() {
        let program = crate::resolve_executable_in_path("agy", None).expect("agy on PATH");
        let listing = super::list_antigravity_models(&program, &std::env::temp_dir())
            .await
            .expect("listing");
        assert!(listing.complete);
        assert!(!listing.models.is_empty());
        eprintln!("{listing:?}");
    }
}
