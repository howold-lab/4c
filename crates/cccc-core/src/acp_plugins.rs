//! Declarative YAML registry for external ACP plugins (`~/.cccc/acp-plugins/*.yaml`).
//!
//! Inspired by Cindy's ACP plugin harness contract:
//! - Plugins are addressed by a validated `plugin_id` (`[a-z0-9_-]`) under the single
//!   `ActorRuntime::AcpPlugin` slot, so adding a new ACP CLI requires zero Rust/TS enum edits.
//! - `mcp_inject` supports `auto` (skip CCCC MCP in solo groups for pure ACP direct bridge,
//!   auto-attach CCCC MCP once a 2nd member joins), `always`, or `never`.

use crate::HomeLayout;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum AcpMcpInjectPolicy {
    /// Default unified mode: attach lightweight CCCC MCP across solo and multi-member
    /// groups so presentations, file sending, tasks, and `@peer` collaboration work
    /// without restarting when members join or leave, while normal user replies stream
    /// directly over ACP.
    #[default]
    Auto,
    /// Always attach CCCC MCP regardless of group member count.
    Always,
    /// Never attach CCCC MCP (pure standalone external ACP agent).
    Never,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum AcpPluginPermissionPolicy {
    #[default]
    Interactive,
    AllowOnce,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AcpPluginSpec {
    pub id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub description: String,
    pub command: Vec<String>,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    #[serde(default)]
    pub mcp_inject: AcpMcpInjectPolicy,
    #[serde(default)]
    pub permission_policy: AcpPluginPermissionPolicy,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AcpPluginSummary {
    pub id: String,
    pub title: String,
    pub description: String,
    pub command: Vec<String>,
    pub mcp_inject: AcpMcpInjectPolicy,
    pub permission_policy: AcpPluginPermissionPolicy,
    pub available: bool,
    pub source_path: String,
}

pub fn validate_plugin_id(id: &str) -> io::Result<()> {
    let trimmed = id.trim();
    if trimmed.is_empty() || trimmed.len() > 64 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "acp_plugin_id must be 1..=64 characters",
        ));
    }
    if !trimmed
        .bytes()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "acp_plugin_id must contain only lowercase letters, digits, '-' or '_'",
        ));
    }
    Ok(())
}

/// Resolves whether CCCC MCP should be injected into an ACP plugin session.
#[must_use]
pub const fn should_inject_mcp(
    policy: AcpMcpInjectPolicy,
    _non_internal_actor_count: usize,
) -> bool {
    match policy {
        AcpMcpInjectPolicy::Auto | AcpMcpInjectPolicy::Always => true,
        AcpMcpInjectPolicy::Never => false,
    }
}

fn candidate_paths(dir: &Path, id: &str) -> [PathBuf; 2] {
    [dir.join(format!("{id}.yaml")), dir.join(format!("{id}.yml"))]
}

fn parse_manifest(path: &Path) -> io::Result<AcpPluginSpec> {
    let raw = std::fs::read_to_string(path)?;
    let mut spec: AcpPluginSpec = serde_yaml::from_str(&raw).map_err(|error| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("Invalid ACP plugin manifest {}: {error}", path.display()),
        )
    })?;
    spec.id = spec.id.trim().to_owned();
    validate_plugin_id(&spec.id)?;
    if spec.command.is_empty() || spec.command[0].trim().is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("ACP plugin {} has an empty command", spec.id),
        ));
    }
    if spec.title.trim().is_empty() {
        spec.title = spec.id.clone();
    } else {
        spec.title = spec.title.trim().to_owned();
    }
    spec.description = spec.description.trim().to_owned();
    Ok(spec)
}

fn command_available(program: &str) -> bool {
    let trimmed = program.trim();
    if trimmed.is_empty() {
        return false;
    }
    let path = Path::new(trimmed);
    if path.components().count() > 1 {
        return path.is_file();
    }
    let Some(path_env) = std::env::var_os("PATH") else {
        return false;
    };
    std::env::split_paths(&path_env).any(|dir| {
        let candidate = dir.join(trimmed);
        candidate.is_file()
    })
}

pub fn load_plugin(home: &HomeLayout, id: &str) -> io::Result<AcpPluginSpec> {
    validate_plugin_id(id)?;
    let dir = home.acp_plugins_dir();
    for path in candidate_paths(&dir, id.trim()) {
        if path.is_file() {
            let spec = parse_manifest(&path)?;
            if spec.id != id.trim() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!(
                        "ACP plugin manifest {} declares id '{}' instead of '{}'",
                        path.display(),
                        spec.id,
                        id.trim()
                    ),
                ));
            }
            return Ok(spec);
        }
    }
    // Fallback: scan directory in case file name differs from manifest `id`.
    if let Ok(entries) = std::fs::read_dir(&dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            let ext = path.extension().and_then(|v| v.to_str()).unwrap_or("");
            if !matches!(ext, "yaml" | "yml") || !path.is_file() {
                continue;
            }
            if let Ok(spec) = parse_manifest(&path)
                && spec.id == id.trim()
            {
                return Ok(spec);
            }
        }
    }
    Err(io::Error::new(
        io::ErrorKind::NotFound,
        format!(
            "ACP plugin '{}' not found in {}",
            id.trim(),
            dir.display()
        ),
    ))
}

pub fn list_plugins(home: &HomeLayout) -> Vec<AcpPluginSummary> {
    let dir = home.acp_plugins_dir();
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut by_id = BTreeMap::<String, AcpPluginSummary>::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let ext = path.extension().and_then(|v| v.to_str()).unwrap_or("");
        if !matches!(ext, "yaml" | "yml") || !path.is_file() {
            continue;
        }
        let Ok(spec) = parse_manifest(&path) else {
            continue;
        };
        let available = command_available(&spec.command[0]);
        by_id.entry(spec.id.clone()).or_insert(AcpPluginSummary {
            id: spec.id,
            title: spec.title,
            description: spec.description,
            command: spec.command,
            mcp_inject: spec.mcp_inject,
            permission_policy: spec.permission_policy,
            available,
            source_path: path.to_string_lossy().into_owned(),
        });
    }
    by_id.into_values().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_plugin_ids_and_rejects_traversal() {
        assert!(validate_plugin_id("claude-code-acp").is_ok());
        assert!(validate_plugin_id("my_agent_1").is_ok());
        assert!(validate_plugin_id("").is_err());
        assert!(validate_plugin_id("../evil").is_err());
        assert!(validate_plugin_id("UpperCase").is_err());
        assert!(validate_plugin_id("has space").is_err());
    }

    #[test]
    fn resolves_on_demand_mcp_injection_policy() {
        assert!(should_inject_mcp(AcpMcpInjectPolicy::Auto, 0));
        assert!(should_inject_mcp(AcpMcpInjectPolicy::Auto, 1));
        assert!(should_inject_mcp(AcpMcpInjectPolicy::Auto, 2));
        assert!(should_inject_mcp(AcpMcpInjectPolicy::Always, 1));
        assert!(!should_inject_mcp(AcpMcpInjectPolicy::Never, 1));
        assert!(!should_inject_mcp(AcpMcpInjectPolicy::Never, 5));
    }

    #[test]
    fn lists_and_loads_yaml_plugin_manifests() {
        let temp = tempfile::tempdir().expect("tempdir");
        let home = HomeLayout::from_path(temp.path()).expect("home");
        std::fs::create_dir_all(home.acp_plugins_dir()).expect("mkdir");
        std::fs::write(
            home.acp_plugins_dir().join("demo-acp.yaml"),
            r#"
id: demo-acp
title: Demo ACP Agent
description: Pure ACP streaming plugin
command: ["python3", "/tmp/demo.py"]
mcp_inject: auto
permission_policy: interactive
"#,
        )
        .expect("write");

        let listed = list_plugins(&home);
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].id, "demo-acp");
        assert_eq!(listed[0].title, "Demo ACP Agent");
        assert_eq!(listed[0].mcp_inject, AcpMcpInjectPolicy::Auto);

        let loaded = load_plugin(&home, "demo-acp").expect("load");
        assert_eq!(loaded.command, vec!["python3", "/tmp/demo.py"]);
    }
}
