//! macOS preferences through the system's own `defaults` command.

use anyhow::Result;
use plist::{Dictionary, Value};
use std::ffi::OsStr;
use std::path::Path;

fn defaults(args: &[&OsStr]) -> Result<Vec<u8>> {
    let out = std::process::Command::new("/usr/bin/defaults")
        .args(args)
        .stdin(std::process::Stdio::null())
        .output()?;
    anyhow::ensure!(
        out.status.success(),
        "defaults failed: {}",
        String::from_utf8_lossy(&out.stderr).trim()
    );
    Ok(out.stdout)
}

pub fn list_domains() -> Result<Vec<String>> {
    let out = defaults(&["domains".as_ref()])?;
    Ok(String::from_utf8_lossy(&out)
        .trim()
        .split(", ")
        .filter(|d| !d.is_empty())
        .map(String::from)
        .collect())
}

pub fn read_domain(domain: &str) -> Result<Dictionary> {
    let out = defaults(&["export".as_ref(), domain.as_ref(), "-".as_ref()])?;
    match Value::from_reader(std::io::Cursor::new(out))? {
        Value::Dictionary(dict) => Ok(dict),
        _ => anyhow::bail!("'{domain}' is not a dictionary"),
    }
}

pub fn export(domain: &str, path: &Path) -> Result<()> {
    defaults(&["export".as_ref(), domain.as_ref(), path.as_ref()]).map(drop)
}

/// Sets the keys in the file; other keys of the domain are left alone.
pub fn import(domain: &str, path: &Path) -> Result<()> {
    defaults(&["import".as_ref(), domain.as_ref(), path.as_ref()]).map(drop)
}
