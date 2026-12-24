//! Which project paths a shared folder carries. Generated folders, private
//! keys, hidden files and names another platform cannot store stay local.

/// Whether a file may be shared.
#[must_use]
pub fn allowed(name: &str) -> bool {
    allowed_path(name, false)
}

/// Whether a file or, with `directory`, a folder may be shared.
#[must_use]
pub fn allowed_path(name: &str, directory: bool) -> bool {
    check(name, directory, false)
}

/// The same for the folder that members exchange directly. It also carries hidden project
/// files such as `.eslintrc`, as Git does, but no credentials and no tool caches.
#[must_use]
pub fn shared_path(name: &str, directory: bool) -> bool {
    check(name, directory, true)
}

/// Hidden names that hold credentials, belong to one computer, or can be generated again.
fn private_hidden(name: &str) -> bool {
    let example = [".example", ".sample", ".template"]
        .iter()
        .any(|end| name.ends_with(end));
    name.starts_with(".cccc")
        || (name == ".env" || name.starts_with(".env.") || name == ".envrc") && !example
        || matches!(
            name,
            ".git"
                | ".hg"
                | ".svn"
                | ".jj"
                | ".ssh"
                | ".gnupg"
                | ".aws"
                | ".azure"
                | ".kube"
                | ".docker"
                | ".direnv"
                | ".dockercfg"
                | ".kubeconfig"
                | ".terraformrc"
                | ".terraform.d"
                | ".vault-token"
                | ".s3cfg"
                | ".boto"
                | ".htdigest"
                | ".netrc"
                | ".npmrc"
                | ".yarnrc"
                | ".yarnrc.yml"
                | ".pypirc"
                | ".pgpass"
                | ".my.cnf"
                | ".htpasswd"
                | ".git-credentials"
                | ".terraform"
                | ".ds_store"
                | ".localized"
                | ".venv"
                | ".cache"
                | ".next"
                | ".nuxt"
                | ".turbo"
                | ".gradle"
                | ".tox"
                | ".parcel-cache"
                | ".pytest_cache"
                | ".mypy_cache"
                | ".ruff_cache"
        )
        || name.starts_with("._")
        || name.ends_with("_history")
        || name.ends_with(".swp")
        || name.starts_with(".#")
        || name.starts_with(".nfs")
        || name.starts_with(".tmp")
}

/// More names that hold credentials. `folder` is the name of the parent folder, if any.
fn private_visible(folder: Option<&str>, name: &str) -> bool {
    let end = name.rsplit('.').next().unwrap_or_default();
    matches!(end, "jks" | "keystore" | "kdbx" | "ppk" | "ovpn")
        || matches!(
            name,
            "secrets.yml" | "credentials.yaml" | "credentials.yml" | "settings.local.json"
        )
        || name.ends_with(".tfstate")
        || name.contains(".tfstate.")
        // Elsewhere this is an ordinary name, such as a translation.
        || name == "auth.json" && folder.is_none_or(|f| f.starts_with('.'))
        || folder == Some(".claude") && name == "worktrees"
        || folder == Some(".config")
            && matches!(
                name,
                "gcloud" | "gh" | "glab-cli" | "stripe" | "op" | "helm" | "sops" | "doctl"
                    | "rclone" | "configstore" | "hub"
            )
}

fn check(name: &str, directory: bool, hidden: bool) -> bool {
    let mut folder: Option<String> = None;
    let mut fixture = false;
    let mut components = name.split('/').peekable();
    while let Some(part) = components.next() {
        let is_dir = directory || components.peek().is_some();
        fixture |= is_dir
            && (matches!(part, "fixtures" | "testdata" | "tests") || part.ends_with("_tests"));
        if part.is_empty()
            || part.ends_with(['.', ' '])
            || part.contains(['\\', ':', '<', '>', '"', '|', '?', '*'])
            || part.chars().any(char::is_control)
        {
            return false;
        }
        let lower = part.to_lowercase();
        let p = lower.as_str();
        // A Windows device name remains reserved with an extension or spaces before it.
        let stem = p
            .split('.')
            .next()
            .unwrap_or_default()
            .trim_end_matches(' ');
        if matches!(stem, "con" | "prn" | "aux" | "nul" | "conin$" | "conout$")
            || stem
                .strip_prefix("lpt")
                .or_else(|| stem.strip_prefix("com"))
                .is_some_and(|n| {
                    matches!(
                        n,
                        "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
                    )
                })
        {
            return false;
        }
        if hidden && !fixture && private_visible(folder.as_deref(), p) {
            return false;
        }
        folder = Some(lower.clone());
        if p.starts_with('.') && hidden {
            if private_hidden(p) {
                return false;
            }
        } else if p.starts_with('.') {
            if matches!(
                p,
                ".github"
                    | ".gitignore"
                    | ".gitattributes"
                    | ".dockerignore"
                    | ".env.example"
                    | ".travis.yml"
                    | ".cargo"
                    | ".cargo_vcs_info.json"
                    | ".config"
                    | ".vitepress"
            ) || fixture
                && (p == ".initialized" || p.starts_with(".rust-") && p.contains("-migrated-"))
            {
                continue;
            }
            return false;
        }
        if matches!(
            p,
            "node_modules"
                | "target"
                | "dist"
                | "build"
                | "__pycache__"
                | "id_rsa"
                | "id_ed25519"
                | "id_ecdsa"
                | "id_dsa"
        ) {
            return false;
        }
        if !fixture
            && ((!is_dir && p == "credentials")
                || matches!(p.rsplit('.').next(), Some("pem" | "key" | "p12" | "pfx"))
                || matches!(
                    p,
                    "credentials.json"
                        | "credentials.toml"
                        | "secrets"
                        | "secrets.json"
                        | "secrets.yaml"
                        | "secrets.toml"
                ))
        {
            return false;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hidden_project_files_are_shared_but_private_ones_are_not() {
        for name in [
            ".eslintrc",
            ".prettierrc.json",
            ".editorconfig",
            ".nvmrc",
            ".vscode/settings.json",
            ".claude/skills/a/SKILL.md",
            "src/locales/en/auth.json",
            ".github/workflows/ci.yml",
            ".gitignore",
            ".env.example",
            "app/.env.sample",
        ] {
            assert!(shared_path(name, false), "{name}");
        }
        for name in [
            ".env",
            ".ENV",
            ".env.local",
            ".envrc",
            ".npmrc",
            ".ssh/config",
            ".aws/credentials",
            ".git/config",
            ".cccc-tmp-1",
            ".DS_Store",
            ".venv/bin/python",
            ".direnv/env",
            ".config/gh/hosts.yml",
            ".config/gcloud/x",
            ".zsh_history",
            "auth.json",
            ".codex/auth.json",
            "infra/terraform.tfstate.backup",
            "deploy/secrets.yml",
            "app.keystore",
            ".vscode/server.key",
            ".config/secrets.json",
            ".config/id_rsa",
        ] {
            assert!(!shared_path(name, false), "{name}");
        }
        assert!(!allowed(".eslintrc"), "the earlier version stays as it was");
    }
}
