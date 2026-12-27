//! Compare local macOS defaults with exported plist files.

use crate::config::DefaultsConfig;
use crate::defaults::export::plist_path_for_domain;
use crate::defaults::paths::get_defaults_dir;
use anyhow::Result;
use plist::Value;
use std::collections::HashMap;
use std::path::Path;

/// Represents a difference in a single key between local and dotfiles.
#[derive(Debug, Clone, PartialEq)]
pub enum KeyDiff {
    /// Key exists only in local (system)
    OnlyLocal(Value),
    /// Key exists only in dotfiles
    OnlyDotfiles(Value),
    /// Key exists in both but values differ
    Changed { local: Value, dotfiles: Value },
}

/// All differences for a single domain.
#[derive(Debug, Clone)]
pub struct DomainDiff {
    pub domain: String,
    pub keys: HashMap<String, KeyDiff>,
}

impl DomainDiff {
    pub fn is_empty(&self) -> bool {
        self.keys.is_empty()
    }

    pub fn has_conflicts(&self) -> bool {
        self.keys
            .values()
            .any(|d| matches!(d, KeyDiff::Changed { .. }))
    }
}

/// Read a plist file and return it as a HashMap of key -> Value.
fn read_plist_file(path: &Path) -> Result<HashMap<String, Value>> {
    let value = Value::from_file(path)?;
    match value {
        Value::Dictionary(dict) => Ok(dict.into_iter().collect()),
        _ => Ok(HashMap::new()),
    }
}

/// Compare local system defaults with the exported plist file for one domain.
pub fn diff_domain(
    domain: &str,
    dotfiles_path: &Path,
    config: &DefaultsConfig,
) -> Result<DomainDiff> {
    let defaults_dir = get_defaults_dir(dotfiles_path, config);
    let plist_path = plist_path_for_domain(&defaults_dir, domain);

    // Read dotfiles version (may not exist)
    let dotfiles_data = if plist_path.exists() {
        read_plist_file(&plist_path)?
    } else {
        HashMap::new()
    };

    // Read local system version
    let local_data: HashMap<String, Value> = crate::defaults::system::read_domain(domain)
        .map(|dict| dict.into_iter().collect())
        .unwrap_or_default();

    // Collect all unique keys from both sources
    let all_keys: std::collections::HashSet<&String> =
        local_data.keys().chain(dotfiles_data.keys()).collect();

    let mut keys = HashMap::new();
    for key in all_keys {
        match (local_data.get(key), dotfiles_data.get(key)) {
            (Some(local), None) => {
                keys.insert(key.clone(), KeyDiff::OnlyLocal(local.clone()));
            }
            (None, Some(dotfiles)) => {
                keys.insert(key.clone(), KeyDiff::OnlyDotfiles(dotfiles.clone()));
            }
            (Some(local), Some(dotfiles)) => {
                if local != dotfiles {
                    keys.insert(
                        key.clone(),
                        KeyDiff::Changed {
                            local: local.clone(),
                            dotfiles: dotfiles.clone(),
                        },
                    );
                }
            }
            (None, None) => unreachable!(),
        }
    }

    Ok(DomainDiff {
        domain: domain.to_string(),
        keys,
    })
}

/// Diff all domains that have exported plist files in the defaults directory.
pub fn diff_all(dotfiles_path: &Path, config: &DefaultsConfig) -> Result<Vec<DomainDiff>> {
    let defaults_dir = get_defaults_dir(dotfiles_path, config);
    if !defaults_dir.exists() {
        return Ok(vec![]);
    }

    let mut diffs = Vec::new();
    for entry in std::fs::read_dir(&defaults_dir)? {
        let entry = entry?;
        let path = entry.path();
        if path.extension().map(|e| e == "plist").unwrap_or(false) {
            if let Some(stem) = path.file_stem() {
                let domain = stem.to_string_lossy().to_string();
                let diff = diff_domain(&domain, dotfiles_path, config)?;
                if !diff.is_empty() {
                    diffs.push(diff);
                }
            }
        }
    }
    diffs.sort_by(|a, b| a.domain.cmp(&b.domain));
    Ok(diffs)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_domain_diff_is_empty() {
        let diff = DomainDiff {
            domain: "com.apple.dock".to_string(),
            keys: HashMap::new(),
        };
        assert!(diff.is_empty());
        assert!(!diff.has_conflicts());
    }

    #[test]
    fn test_domain_diff_has_conflicts() {
        let mut keys = HashMap::new();
        keys.insert(
            "autohide".to_string(),
            KeyDiff::Changed {
                local: Value::Boolean(true),
                dotfiles: Value::Boolean(false),
            },
        );
        let diff = DomainDiff {
            domain: "com.apple.dock".to_string(),
            keys,
        };
        assert!(!diff.is_empty());
        assert!(diff.has_conflicts());
    }

    #[test]
    fn test_domain_diff_no_conflicts_only_additions() {
        let mut keys = HashMap::new();
        keys.insert(
            "newkey".to_string(),
            KeyDiff::OnlyLocal(Value::Boolean(true)),
        );
        let diff = DomainDiff {
            domain: "com.apple.dock".to_string(),
            keys,
        };
        assert!(!diff.is_empty());
        assert!(!diff.has_conflicts());
    }

    #[test]
    fn test_domain_diff_only_dotfiles() {
        let mut keys = HashMap::new();
        keys.insert(
            "removed_key".to_string(),
            KeyDiff::OnlyDotfiles(Value::Integer(42.into())),
        );
        let diff = DomainDiff {
            domain: "com.apple.dock".to_string(),
            keys,
        };
        assert!(!diff.is_empty());
        assert!(!diff.has_conflicts());
    }
}
