use crate::cli::ConfigCmd;
use crate::config::{find_config, is_lua, HeimdalConfig};
use crate::utils::{info, success, warning};
use anyhow::{Context, Result};
use std::path::Path;

pub fn run(action: ConfigCmd) -> Result<()> {
    match action {
        ConfigCmd::Convert { config, preview } => convert(config.as_deref(), preview),
    }
}

/// Turn heimdal.yaml into heimdal.lua, moving the YAML file to the backups.
fn convert(config: Option<&str>, preview: bool) -> Result<()> {
    let yaml_path = match config {
        Some(p) => crate::utils::expand_path(p),
        None => find_config(&crate::state::State::load()?.dotfiles_path)?,
    };
    anyhow::ensure!(!is_lua(&yaml_path), "The config is already heimdal.lua");
    let yaml = std::fs::read_to_string(&yaml_path)
        .with_context(|| format!("Cannot read {}", yaml_path.display()))?;
    let original: HeimdalConfig = serde_yaml_ng::from_str(&yaml)
        .map_err(|e| crate::error::HeimdallError::Config(e.to_string()))?;
    let lua_path = yaml_path.with_file_name("heimdal.lua");

    let with_comments = crate::lua_convert::with_comments(&yaml)
        .filter(|lua| means_the_same(lua, &lua_path, &original));
    let kept_comments = with_comments.is_some();
    let lua = match with_comments {
        Some(lua) => lua,
        None => crate::lua_convert::without_comments(&serde_yaml_ng::from_str(&yaml)?)
            .filter(|lua| means_the_same(lua, &lua_path, &original))
            .context("This config can't be converted automatically. Nothing was changed.")?,
    };

    if preview {
        print!("{lua}");
        return Ok(());
    }
    anyhow::ensure!(!lua_path.exists(), "{} already exists", lua_path.display());
    crate::utils::atomic_write(&lua_path, lua.as_bytes())?;
    let backup = crate::symlink::backup_path(&yaml_path, &crate::utils::home_dir()?);
    crate::utils::ensure_parent_exists(&backup)?;
    // Copy first: the backup may be on another disk, where a move fails.
    std::fs::copy(&yaml_path, &backup)?;
    std::fs::remove_file(&yaml_path)?;

    success(&format!("Created {}", lua_path.display()));
    if !kept_comments {
        warning("The comments couldn't be carried over. They are in the original.");
    }
    info(&format!(
        "The original is now {}",
        crate::progress::tilde(&backup)
    ));
    info("Check it with 'heimdal apply --dry-run', then commit both changes.");
    Ok(())
}

fn means_the_same(lua: &str, path: &Path, original: &HeimdalConfig) -> bool {
    let Ok((config, _, _)) = crate::lua_config::load(lua, path) else {
        return false;
    };
    match (
        serde_yaml_ng::to_value(config),
        serde_yaml_ng::to_value(original),
    ) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}
