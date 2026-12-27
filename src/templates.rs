use anyhow::Result;
use once_cell::sync::Lazy;
use regex::Regex;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

// Matches {{ variable }}, {{ env.VAR }}, and {{ secret:name }}
static VAR_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"\{\{\s*([\w.:]+)\s*\}\}").unwrap());

/// Substitute {{ variable }} placeholders. Unknown vars are preserved + warned.
/// Also resolves {{ secret:name }} directly from the OS keychain.
pub fn render_string(content: &str, vars: &HashMap<String, String>) -> String {
    render_with(content, vars, |name| {
        crate::secrets::get_secret(name)
            .map_err(|_| {
                crate::utils::warning(&format!(
                    "Secret '{}' not found in keychain — placeholder preserved",
                    name
                ))
            })
            .ok()
    })
}

/// Render without revealing secrets, for output that may be shared or logged.
/// They appear as `<secret:name>`, and the keychain isn't read.
pub fn render_redacted(content: &str, explicit: &HashMap<String, String>) -> String {
    let mut vars = system_vars();
    for (k, v) in std::env::vars() {
        let upper = k.to_uppercase();
        let sensitive = ["TOKEN", "SECRET", "PASS", "KEY", "CREDENTIAL"]
            .iter()
            .any(|s| upper.contains(s));
        let v = if sensitive { format!("<env.{k}>") } else { v };
        vars.insert(format!("env.{k}"), v);
    }
    for (k, v) in explicit {
        let v = secret_ref(v).map_or_else(|| v.clone(), |name| format!("<secret:{name}>"));
        vars.insert(k.clone(), v);
    }
    render_with(content, &vars, |name| Some(format!("<secret:{name}>")))
}

fn render_with(
    content: &str,
    vars: &HashMap<String, String>,
    secret: impl Fn(&str) -> Option<String>,
) -> String {
    VAR_RE
        .replace_all(content, |caps: &regex::Captures| {
            let key = &caps[1];
            if let Some(name) = key.strip_prefix("secret:") {
                return secret(name).unwrap_or_else(|| caps[0].to_string());
            }
            match vars.get(key) {
                Some(val) => val.clone(),
                None => {
                    crate::utils::warning(&format!("Undefined template variable: {}", key));
                    caps[0].to_string()
                }
            }
        })
        .to_string()
}

/// The secret name in a variable whose whole value is `{{ secret:name }}`.
fn secret_ref(value: &str) -> Option<&str> {
    value
        .trim()
        .strip_prefix("{{")?
        .strip_suffix("}}")?
        .trim()
        .strip_prefix("secret:")
        .map(str::trim)
}

/// Whether rendering `content` puts a secret in the output.
fn uses_secret(content: &str, explicit: &HashMap<String, String>) -> bool {
    VAR_RE.captures_iter(content).any(|caps| {
        caps[1].starts_with("secret:")
            || explicit
                .get(&caps[1])
                .is_some_and(|v| secret_ref(v).is_some())
    })
}

/// System variables: hostname, username, os, home
pub fn system_vars() -> HashMap<String, String> {
    let mut vars = HashMap::new();
    vars.insert("hostname".to_string(), crate::utils::hostname());
    vars.insert("username".to_string(), whoami::username());
    vars.insert("os".to_string(), crate::utils::os_name().to_string());
    vars.insert(
        "home".to_string(),
        dirs::home_dir()
            .unwrap_or_default()
            .to_string_lossy()
            .to_string(),
    );
    vars
}

/// Build combined variable map. env_prefix is "env" so env vars are {{ env.HOME }}.
pub fn build_vars(explicit: &HashMap<String, String>, env_prefix: &str) -> HashMap<String, String> {
    let mut vars = system_vars();
    for (k, v) in std::env::vars() {
        vars.insert(format!("{}.{}", env_prefix, k), v);
    }
    // Explicit vars override system/env
    for (k, v) in explicit {
        vars.insert(k.clone(), v.clone());
    }
    // Resolve {{ secret:name }} values
    let keys: Vec<String> = vars.keys().cloned().collect();
    for k in keys {
        let v = vars[&k].clone();
        if let Some(secret_name) = secret_ref(&v) {
            match crate::secrets::get_secret(secret_name) {
                Ok(resolved) => {
                    vars.insert(k, resolved);
                }
                Err(_) => {
                    crate::utils::warning(&format!(
                        "Secret '{}' not found in keychain — variable '{}' left as placeholder",
                        secret_name, k
                    ));
                }
            }
        }
    }
    vars
}

/// Error when a template's destination is the user's own file.
pub const NOT_OURS: &str =
    "has changes heimdal didn't make, so it wasn't updated from its template";

/// What `render_file` did, or in a dry run would do.
#[derive(Debug, PartialEq, Eq)]
pub enum Rendered {
    Created,
    Updated,
    Unchanged,
    /// Dry run only: the template has secrets, which a preview doesn't read, so
    /// it can't be compared with the existing file.
    NotCompared,
}

/// How to treat an existing file that heimdal didn't render.
#[derive(Clone, Copy)]
pub struct RenderOptions<'a> {
    pub dry_run: bool,
    pub force: bool,
    pub backup: bool,
    pub home_dir: &'a Path,
}

/// Render a template file to a destination. `rendered` is
/// `State::rendered_templates`: it tells files heimdal wrote, which it may
/// replace, from the user's own, which need `--force` or `--backup`.
pub fn render_file(
    src: &Path,
    dest: &Path,
    explicit: &HashMap<String, String>,
    opts: RenderOptions,
    rendered: &mut BTreeMap<PathBuf, String>,
) -> Result<Rendered> {
    let content = std::fs::read_to_string(src)
        .map_err(|e| anyhow::anyhow!("Cannot read template '{}': {}", src.display(), e))?;

    let has_secret = uses_secret(&content, explicit);
    if opts.dry_run {
        for line in render_redacted(&content, explicit).lines() {
            crate::utils::verbose(line);
        }
        if has_secret && dest.symlink_metadata().is_ok() {
            return Ok(Rendered::NotCompared);
        } else if has_secret {
            return Ok(Rendered::Created);
        }
    }

    let output = render_string(&content, &build_vars(explicit, "env"));
    let hash = |bytes: &[u8]| blake3::hash(bytes).to_hex().to_string();

    let meta = std::fs::symlink_metadata(dest).ok();
    let is_file = meta.as_ref().is_some_and(|m| m.is_file());
    let mut result = Rendered::Created;
    if meta.is_some() {
        let current = is_file.then(|| std::fs::read(dest)).transpose()?;
        result = if current.as_deref() == Some(output.as_bytes()) {
            Rendered::Unchanged
        } else {
            Rendered::Updated
        };
        let ours = current.as_ref().is_some_and(|c| {
            c == output.as_bytes() || rendered.get(dest).is_some_and(|h| *h == hash(c))
        });
        if !ours {
            if opts.dry_run && (opts.backup || opts.force) {
                return Ok(result);
            }
            if opts.backup {
                let backup = crate::symlink::backup_path(dest, opts.home_dir);
                crate::utils::ensure_parent_exists(&backup)?;
                std::fs::rename(dest, &backup)?;
                crate::utils::info(&format!(
                    "Saved the original {} as {}",
                    crate::progress::tilde(dest),
                    crate::progress::tilde(&backup)
                ));
            } else if !opts.force {
                anyhow::bail!("{NOT_OURS}");
            }
        }
    }

    if opts.dry_run {
        return Ok(result);
    }
    crate::utils::ensure_parent_exists(dest)?;
    write_private(dest, output.as_bytes(), has_secret, is_file)?;
    rendered.insert(dest.to_owned(), hash(output.as_bytes()));
    Ok(result)
}

/// Write through a temp file that is owner-only from the start, so a secret is
/// never briefly readable by others. Without a secret, the file ends up with
/// the permissions it had, or the usual defaults. Replaces a symlink at `dest`
/// instead of writing through it (which could put secrets in the repo).
fn write_private(dest: &Path, bytes: &[u8], has_secret: bool, existed: bool) -> Result<()> {
    let name = dest.file_name().unwrap_or_default().to_string_lossy();
    let tmp = dest.with_file_name(format!(".{name}.heimdal.{}", std::process::id()));
    let write = || -> Result<()> {
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        if has_secret {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        std::io::Write::write_all(&mut options.open(&tmp)?, bytes)?;
        if existed && !has_secret {
            if let Ok(meta) = std::fs::metadata(dest) {
                std::fs::set_permissions(&tmp, meta.permissions())?;
            }
        }
        std::fs::rename(&tmp, dest)?;
        Ok(())
    };
    let result = write();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normal_var_substitution_unchanged() {
        let mut vars = std::collections::HashMap::new();
        vars.insert("name".to_string(), "Alice".to_string());
        let result = render_string("Hello {{ name }}", &vars);
        assert_eq!(result, "Hello Alice");
    }

    #[test]
    fn secret_placeholder_preserved_when_secret_not_found() {
        // A secret that doesn't exist in the keychain preserves the placeholder.
        let vars = std::collections::HashMap::new();
        let result = render_string(
            "email: {{ secret:_heimdal_test_nonexistent_secret_ }}",
            &vars,
        );
        assert!(result.contains("secret:_heimdal_test_nonexistent_secret_"));
    }
}

#[cfg(all(test, unix))]
mod write_tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn mode(p: &Path) -> u32 {
        std::fs::metadata(p).unwrap().permissions().mode() & 0o777
    }

    #[test]
    fn secret_files_are_owner_only_and_others_keep_their_mode() {
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("f");
        std::fs::write(&dest, "old").unwrap();
        std::fs::set_permissions(&dest, std::fs::Permissions::from_mode(0o755)).unwrap();

        write_private(&dest, b"plain", false, true).unwrap();
        assert_eq!(mode(&dest), 0o755);
        write_private(&dest, b"secret", true, true).unwrap();
        assert_eq!(mode(&dest), 0o600);
    }

    #[test]
    fn a_symlink_is_replaced_not_written_through() {
        let dir = tempfile::tempdir().unwrap();
        let (target, dest) = (dir.path().join("in-repo"), dir.path().join("f"));
        std::fs::write(&target, "repo").unwrap();
        std::os::unix::fs::symlink(&target, &dest).unwrap();
        write_private(&dest, b"secret", true, false).unwrap();
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "repo");
        assert!(!dest.is_symlink());
    }

    #[test]
    fn detects_direct_and_indirect_secrets() {
        let vars = HashMap::from([
            ("t".to_string(), "{{ secret:tok }}".to_string()),
            ("n".to_string(), "plain".to_string()),
        ]);
        assert!(uses_secret("{{ secret:x }}", &vars));
        assert!(uses_secret("{{ t }}", &vars));
        assert!(!uses_secret("{{ n }}", &vars));
    }
}
