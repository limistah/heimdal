use anyhow::Result;
use std::path::{Path, PathBuf};
use std::process::Command;

pub struct GitRepo {
    pub path: PathBuf,
}

pub struct GitFile {
    pub status: GitStatus,
    pub path: String,
}

#[derive(Debug, PartialEq)]
pub enum GitStatus {
    Modified,
    Added,
    Deleted,
    Untracked,
}

/// Parse `git submodule status` output, returning the paths of submodules
/// that are not initialized (lines prefixed with `-`).
fn parse_uninitialized_submodules(output: &str) -> Vec<String> {
    output
        .lines()
        .filter_map(|l| l.strip_prefix('-'))
        .filter_map(|rest| rest.split_whitespace().nth(1))
        .map(String::from)
        .collect()
}

impl GitRepo {
    /// Clone a remote URL to dest directory (includes submodules).
    pub fn clone(url: &str, dest: &Path) -> Result<Self> {
        let dest_str = dest.to_str().ok_or_else(|| {
            crate::error::HeimdallError::Git("Dotfiles path contains invalid UTF-8".to_string())
        })?;
        let status = Command::new("git")
            .args(["clone", "--recurse-submodules", "--", url, dest_str])
            .status()
            .map_err(|e| crate::error::HeimdallError::Git(format!("Cannot run git: {}", e)))?;

        if !status.success() {
            return Err(crate::error::HeimdallError::Git(format!(
                "git clone failed for '{}'. Check the URL and your network connection.",
                url
            ))
            .into());
        }

        Ok(Self {
            path: dest.to_owned(),
        })
    }

    /// Use an existing local directory as a GitRepo (for --no-clone).
    pub fn open(path: &Path) -> Self {
        Self {
            path: path.to_owned(),
        }
    }

    /// Parse `git status --porcelain` into structured output
    pub fn status(&self) -> Result<Vec<GitFile>> {
        let output = Command::new("git")
            .args(["status", "--porcelain"])
            .current_dir(&self.path)
            .output()
            .map_err(|e| crate::error::HeimdallError::Git(format!("Cannot run git: {}", e)))?;

        if !output.status.success() {
            return Err(crate::error::HeimdallError::Git(format!(
                "git status failed: {}",
                String::from_utf8_lossy(&output.stderr)
            ))
            .into());
        }

        let mut files = Vec::new();
        for line in String::from_utf8_lossy(&output.stdout).lines() {
            if line.len() < 3 {
                continue;
            }
            let xy = &line[..2];
            let path = line[3..].to_string();
            let status = match xy.trim() {
                "M" | " M" | "MM" => GitStatus::Modified,
                "A" | " A" => GitStatus::Added,
                "D" | " D" => GitStatus::Deleted,
                "??" => GitStatus::Untracked,
                _ => GitStatus::Modified, // treat unknown as modified
            };
            files.push(GitFile { status, path });
        }
        Ok(files)
    }

    /// Run `git diff HEAD` and return output as a string
    pub fn diff(&self, _verbose: bool) -> Result<String> {
        let output = Command::new("git")
            .args(["diff", "HEAD"])
            .current_dir(&self.path)
            .output()
            .map_err(|e| crate::error::HeimdallError::Git(format!("Cannot run git: {}", e)))?;

        if !output.status.success() {
            return Err(crate::error::HeimdallError::Git(format!(
                "git diff failed: {}",
                String::from_utf8_lossy(&output.stderr)
            ))
            .into());
        }
        Ok(String::from_utf8_lossy(&output.stdout).to_string())
    }

    /// Stage the given files (or all via `git add -A`) then commit
    pub fn commit(&self, message: &str, files: Option<&[String]>, dry_run: bool) -> Result<()> {
        // First check if there's anything to commit
        let status_out = Command::new("git")
            .args(["status", "--porcelain"])
            .current_dir(&self.path)
            .output()
            .map_err(|e| crate::error::HeimdallError::Git(format!("Cannot run git: {}", e)))?;
        let has_changes = !String::from_utf8_lossy(&status_out.stdout)
            .trim()
            .is_empty();

        if dry_run {
            if has_changes {
                crate::utils::info(&format!("[dry-run] Would commit: {}", message));
            } else {
                crate::utils::info("[dry-run] Nothing to commit");
            }
            return Ok(());
        }

        if !has_changes {
            crate::utils::info("Nothing to commit, working tree clean");
            return Ok(());
        }

        // Stage files
        if let Some(file_list) = files {
            if !file_list.is_empty() {
                let mut cmd = Command::new("git");
                cmd.arg("add").args(file_list).current_dir(&self.path);
                let status = cmd.status().map_err(|e| {
                    crate::error::HeimdallError::Git(format!("Cannot run git: {}", e))
                })?;
                if !status.success() {
                    return Err(
                        crate::error::HeimdallError::Git("git add failed".to_string()).into(),
                    );
                }
            }
        } else {
            // Stage all tracked + new files
            let status = Command::new("git")
                .args(["add", "-A"])
                .current_dir(&self.path)
                .status()
                .map_err(|e| crate::error::HeimdallError::Git(format!("Cannot run git: {}", e)))?;
            if !status.success() {
                return Err(
                    crate::error::HeimdallError::Git("git add -A failed".to_string()).into(),
                );
            }
        }

        // Re-check after staging
        let status_out = Command::new("git")
            .args(["status", "--porcelain"])
            .current_dir(&self.path)
            .output()
            .map_err(|e| crate::error::HeimdallError::Git(format!("Cannot run git: {}", e)))?;
        if String::from_utf8_lossy(&status_out.stdout)
            .trim()
            .is_empty()
        {
            crate::utils::info("Nothing to commit after staging");
            return Ok(());
        }

        // Commit
        let status = Command::new("git")
            .args(["commit", "-m", message])
            .current_dir(&self.path)
            .status()
            .map_err(|e| crate::error::HeimdallError::Git(format!("Cannot run git: {}", e)))?;
        if !status.success() {
            return Err(crate::error::HeimdallError::Git("git commit failed".to_string()).into());
        }
        Ok(())
    }

    /// Pull, returning how many commits came in. The terminal stays attached,
    /// so git and ssh can still ask for a password.
    pub fn pull(&self) -> Result<usize> {
        let before = self.head();
        let status = Command::new("git")
            .args(["pull", "--quiet", "--recurse-submodules"])
            .current_dir(&self.path)
            .status()
            .map_err(|e| crate::error::HeimdallError::Git(format!("Cannot run git: {}", e)))?;
        if !status.success() {
            return Err(crate::error::HeimdallError::Git(
                "git pull failed. Check your network connection and remote configuration."
                    .to_string(),
            )
            .into());
        }
        let (Some(before), Some(after)) = (before, self.head()) else {
            return Ok(0);
        };
        Ok(self
            .stdout(&["rev-list", "--count", &format!("{before}..{after}")])
            .and_then(|n| n.parse().ok())
            .unwrap_or(0))
    }

    fn head(&self) -> Option<String> {
        self.stdout(&["rev-parse", "--verify", "--quiet", "HEAD"])
    }

    fn stdout(&self, args: &[&str]) -> Option<String> {
        let out = Command::new("git")
            .args(args)
            .current_dir(&self.path)
            .output()
            .ok()
            .filter(|o| o.status.success())?;
        Some(String::from_utf8_lossy(&out.stdout).trim().to_string())
    }

    /// Submodules declared in `.gitmodules` that haven't been checked out
    /// yet (`git submodule status` marks them with a leading `-`). Happens
    /// when the repo was cloned without `--recurse-submodules`, used via
    /// `heimdal init --no-clone`, or a pull brought in a new submodule.
    pub fn uninitialized_submodules(&self) -> Vec<String> {
        if !self.path.join(".gitmodules").exists() {
            return vec![];
        }
        Command::new("git")
            .args(["submodule", "status", "--recursive"])
            .current_dir(&self.path)
            .stdin(std::process::Stdio::null())
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| parse_uninitialized_submodules(&String::from_utf8_lossy(&o.stdout)))
            .unwrap_or_default()
    }

    /// Check out any uninitialized submodules (`git submodule update --init
    /// --recursive`), so dotfiles that live in a submodule (e.g. oh-my-zsh)
    /// exist before they're linked or sourced. Returns the submodules that
    /// were initialized; a no-op when there are none.
    pub fn ensure_submodules(&self, dry_run: bool) -> Result<Vec<String>> {
        let missing = self.uninitialized_submodules();
        if missing.is_empty() {
            return Ok(vec![]);
        }
        if dry_run {
            crate::utils::info(&format!(
                "[dry-run] Would run: git submodule update --init --recursive ({})",
                missing.join(", ")
            ));
            return Ok(missing);
        }
        let out = Command::new("git")
            .args(["submodule", "update", "--init", "--recursive"])
            .current_dir(&self.path)
            .stdin(std::process::Stdio::null())
            .output()
            .map_err(|e| crate::error::HeimdallError::Git(format!("Cannot run git: {}", e)))?;
        if !out.status.success() {
            return Err(crate::error::HeimdallError::Git(format!(
                "git submodule update failed: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            ))
            .into());
        }
        Ok(missing)
    }

    pub fn push(&self, dry_run: bool) -> Result<()> {
        if dry_run {
            crate::utils::info("[dry-run] Would run: git push");
            return Ok(());
        }
        let status = Command::new("git")
            .args(["push"])
            .current_dir(&self.path)
            .status()
            .map_err(|e| crate::error::HeimdallError::Git(format!("Cannot run git: {}", e)))?;
        if !status.success() {
            return Err(crate::error::HeimdallError::Git(
                "git push failed. Check your remote configuration.".to_string(),
            )
            .into());
        }
        Ok(())
    }

    pub fn rollback(&self, target: Option<&str>, dry_run: bool) -> Result<()> {
        let rev = target.unwrap_or("HEAD~1");
        if dry_run {
            crate::utils::info(&format!("[dry-run] Would run: git reset --hard {}", rev));
            return Ok(());
        }
        let status = Command::new("git")
            .args(["reset", "--hard", rev])
            .current_dir(&self.path)
            .status()
            .map_err(|e| crate::error::HeimdallError::Git(format!("Cannot run git: {}", e)))?;
        if !status.success() {
            return Err(crate::error::HeimdallError::Git(format!(
                "git reset --hard {} failed",
                rev
            ))
            .into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_uninitialized_submodules() {
        let out = "-4f1c2a0 config/zsh/ohmyzsh\n 9ab33cd vim/pack/x (v1.0)\n+77aa000 tmux/plugins/tpm (heads/main)\n";
        assert_eq!(
            parse_uninitialized_submodules(out),
            vec!["config/zsh/ohmyzsh".to_string()]
        );
        assert!(parse_uninitialized_submodules("").is_empty());
    }
}
