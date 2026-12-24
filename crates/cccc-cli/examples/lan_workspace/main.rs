//! Standalone entry for isolated local tests. The same code ships in cccc.
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
fn main() {
    eprintln!("Shared workspaces require macOS, Linux or Windows.");
    std::process::exit(1);
}
#[cfg(any(target_os = "macos", target_os = "linux", windows))]
#[path = "../../src/lan_workspace/mod.rs"]
#[allow(dead_code)]
mod lan_workspace;

#[cfg(any(target_os = "macos", target_os = "linux", windows))]
#[tokio::main]
async fn main() -> anyhow::Result<()> {
    use clap::Parser;
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    let args = lan_workspace::Args::parse();
    let home = cccc_core::HomeLayout::from_path(
        args.home
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("provide --home"))?
            .canonicalize()?,
    )?;
    lan_workspace::run(home, args).await
}
