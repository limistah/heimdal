//! Small edits to `heimdal.yaml` that keep the user's comments and layout.
//!
//! Serializing `HeimdalConfig` back to YAML drops comments, reorders profiles
//! and spells out every default. So the text itself is edited, by indentation,
//! and the result is used only if it parses to exactly the intended config.
//! Layouts this doesn't understand fall back to a full rewrite, with a backup.

use crate::config::{write_config, HeimdalConfig};
use serde_yaml_ng::Value;
use std::path::Path;

/// Save `config` to `path` by applying `edit` to the current text. A Lua
/// config is a program, so it's left alone; the error then tells the user what
/// to change, as described by `by_hand`.
pub fn save(
    path: &Path,
    config: &HeimdalConfig,
    by_hand: &str,
    edit: impl FnOnce(&str) -> Option<String>,
) -> anyhow::Result<()> {
    anyhow::ensure!(
        !crate::config::is_lua(path),
        "{} is a program, so heimdal doesn't change it. {by_hand}",
        path.display()
    );
    let text = std::fs::read_to_string(path)?;
    let intended = serde_yaml_ng::to_value(config)?;
    let edited = edit(&text).filter(|new| {
        serde_yaml_ng::from_str::<HeimdalConfig>(new)
            .ok()
            .and_then(|c| serde_yaml_ng::to_value(c).ok())
            .is_some_and(|v| v == intended)
    });
    if let Some(new) = edited {
        return crate::utils::atomic_write(path, new.as_bytes());
    }
    let backup = path.with_extension("yaml.bak");
    std::fs::copy(path, &backup)?;
    write_config(path, config)?;
    crate::utils::warning(&format!(
        "heimdal.yaml had to be rewritten, which drops comments. The original is in {}",
        backup.display()
    ));
    Ok(())
}

fn indent(line: &str) -> usize {
    line.len() - line.trim_start().len()
}

fn is_content(line: &str) -> bool {
    let t = line.trim_start();
    !t.is_empty() && !t.starts_with('#')
}

fn is_item(line: &str) -> bool {
    let t = line.trim_start();
    t == "-" || t.starts_with("- ")
}

/// A `key:` line and the lines nested under it.
struct Block {
    key_line: usize,
    /// One past the last content line belonging to the key.
    end: usize,
}

/// Find `path` (nested mapping keys) in block-style YAML.
fn find(lines: &[String], path: &[&str]) -> Option<Block> {
    let mut range = 0..lines.len();
    let mut found = None;
    for key in path {
        let level = indent(lines[range.clone()].iter().find(|l| is_content(l))?);
        let key_line = range.clone().find(|&i| {
            let line = &lines[i];
            is_content(line)
                && indent(line) == level
                && line
                    .trim_start()
                    .split_once(':')
                    .is_some_and(|(k, _)| k.trim_matches(['"', '\'']) == *key)
        })?;
        let mut end = key_line + 1;
        for (i, line) in lines.iter().enumerate().take(range.end).skip(key_line + 1) {
            if !is_content(line) {
                continue;
            }
            // List items may sit at the same indent as their key.
            if indent(line) < level || (indent(line) == level && !is_item(line)) {
                break;
            }
            end = i + 1;
        }
        range = key_line + 1..end;
        found = Some(Block { key_line, end });
    }
    found
}

fn to_lines(text: &str) -> Vec<String> {
    text.lines().map(String::from).collect()
}

fn join(lines: Vec<String>) -> Option<String> {
    Some(lines.join("\n") + "\n")
}

/// `value` as YAML lines for a list item at `indent`.
fn item_lines(value: &Value, indent: usize) -> Option<Vec<String>> {
    let yaml = serde_yaml_ng::to_string(value).ok()?;
    let pad = " ".repeat(indent);
    Some(
        yaml.lines()
            .enumerate()
            .map(|(i, l)| format!("{pad}{}{l}", if i == 0 { "- " } else { "  " }))
            .collect(),
    )
}

/// Append `value` to the list at `path`, creating its last key if missing.
pub fn add_item(text: &str, path: &[&str], value: &Value) -> Option<String> {
    let mut lines = to_lines(text);
    let (at, new) = match find(&lines, path) {
        Some(b) => {
            let first = lines[b.key_line + 1..b.end].iter().find(|l| is_content(l));
            let item_indent = first.map_or(indent(&lines[b.key_line]) + 2, |l| indent(l));
            if first.is_none() {
                // `key: []` or `key:` — turn it into a block list.
                let line = &lines[b.key_line];
                let (key, rest) = line.split_once(':')?;
                let comment = rest.trim().strip_prefix("[]").unwrap_or(rest.trim()).trim();
                if !comment.is_empty() && !comment.starts_with('#') {
                    return None;
                }
                let sep = if comment.is_empty() { "" } else { " " };
                lines[b.key_line] = format!("{key}:{sep}{comment}");
            }
            (b.end, item_lines(value, item_indent)?)
        }
        None => {
            let (key, parent) = path.split_last()?;
            let b = find(&lines, parent)?;
            let first = lines[b.key_line + 1..b.end]
                .iter()
                .find(|l| is_content(l))?;
            let pad = indent(first);
            let mut new = vec![format!("{}{key}:", " ".repeat(pad))];
            new.extend(item_lines(value, pad + 2)?);
            (b.end, new)
        }
    };
    lines.splice(at..at, new);
    join(lines)
}

/// Remove the items `matches` accepts from the list at `path`.
pub fn remove_items(text: &str, path: &[&str], matches: impl Fn(&Value) -> bool) -> Option<String> {
    let mut lines = to_lines(text);
    let b = find(&lines, path)?;
    let level = indent(lines[b.key_line + 1..b.end].iter().find(|l| is_item(l))?);
    let starts: Vec<usize> = (b.key_line + 1..b.end)
        .filter(|&i| is_item(&lines[i]) && indent(&lines[i]) == level)
        .collect();
    let mut left = starts.len();
    // Backwards, so removing an item doesn't shift the ones still to check.
    for (n, &start) in starts.iter().enumerate().rev() {
        let limit = *starts.get(n + 1).unwrap_or(&b.end);
        let end = (start + 1..limit)
            .find(|&i| !is_content(&lines[i]))
            .unwrap_or(limit);
        let parsed: Value = serde_yaml_ng::from_str(&lines[start..end].join("\n")).ok()?;
        if matches(parsed.get(0)?) {
            lines.drain(start..end);
            left -= 1;
        }
    }
    if left == 0 {
        lines[b.key_line] = format!("{} []", lines[b.key_line].trim_end());
    }
    join(lines)
}

/// Add an entry to the mapping at `path`.
pub fn add_entry(text: &str, path: &[&str], key: &str, value: &Value) -> Option<String> {
    let mut lines = to_lines(text);
    let b = find(&lines, path)?;
    let first = lines[b.key_line + 1..b.end]
        .iter()
        .find(|l| is_content(l))?;
    let pad = " ".repeat(indent(first));
    let entry = serde_yaml_ng::Mapping::from_iter([(Value::from(key), value.clone())]);
    let yaml = serde_yaml_ng::to_string(&entry).ok()?;
    let new: Vec<String> = yaml.lines().map(|l| format!("{pad}{l}")).collect();
    lines.splice(b.end..b.end, new);
    join(lines)
}

#[cfg(test)]
mod tests {
    use super::*;

    const YAML: &str = "\
# top
heimdal:
  version: \"1\"
profiles:
  work:
    packages:
      homebrew:
        - git # keep me
        # about jq
        - jq
      apt: [] # none yet
      mas:
        - id: 42
          name: Slack
  # home laptop
  home:
    extends: work

parallel_jobs: 2 # slow disk
";
    const BREW: &[&str] = &["profiles", "work", "packages", "homebrew"];

    #[test]
    fn adds_to_block_empty_and_missing_lists() {
        let add = |mgr| {
            add_item(
                YAML,
                &["profiles", "work", "packages", mgr],
                &Value::from("x"),
            )
            .unwrap()
        };
        assert_eq!(
            add("homebrew"),
            YAML.replace("        - jq\n", "        - jq\n        - x\n")
        );
        assert_eq!(
            add("apt"),
            YAML.replace("apt: [] # none yet\n", "apt: # none yet\n        - x\n")
        );
        assert_eq!(
            add("dnf"),
            YAML.replace("name: Slack\n", "name: Slack\n      dnf:\n        - x\n")
        );
    }

    #[test]
    fn removes_scalars_and_objects() {
        assert_eq!(
            remove_items(YAML, BREW, |v| v.as_str() == Some("git")).unwrap(),
            YAML.replace("        - git # keep me\n", "")
        );
        assert_eq!(
            remove_items(YAML, BREW, |v| v.as_str() == Some("jq")).unwrap(),
            YAML.replace("        - jq\n", "")
        );
        let mas = &["profiles", "work", "packages", "mas"];
        assert_eq!(
            remove_items(YAML, mas, |v| v.get("name").and_then(|n| n.as_str())
                == Some("Slack"))
            .unwrap(),
            YAML.replace(
                "mas:\n        - id: 42\n          name: Slack\n",
                "mas: []\n"
            )
        );
    }

    #[test]
    fn adds_a_profile_after_the_last_one() {
        let value: Value = serde_yaml_ng::from_str("{ extends: home }").unwrap();
        assert_eq!(
            add_entry(YAML, &["profiles"], "new", &value).unwrap(),
            YAML.replace(
                "    extends: work\n",
                "    extends: work\n  new:\n    extends: home\n"
            )
        );
    }

    #[test]
    fn unsupported_layout_falls_back_with_a_backup() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("heimdal.yaml");
        let flow =
            "# hi\nheimdal: { version: \"1\" }\nprofiles: { a: { packages: { apt: [x] } } }\n";
        std::fs::write(&path, flow).unwrap();
        let mut config = crate::config::load_config(&path).unwrap();
        config
            .profiles
            .get_mut("a")
            .unwrap()
            .packages
            .apt
            .push("y".into());
        let at = ["profiles", "a", "packages", "apt"];
        save(&path, &config, "", |t| add_item(t, &at, &Value::from("y"))).unwrap();

        let saved = crate::config::load_config(&path).unwrap();
        assert_eq!(saved.profiles["a"].packages.apt, ["x", "y"]);
        let backup = std::fs::read_to_string(dir.path().join("heimdal.yaml.bak")).unwrap();
        assert_eq!(backup, flow);
    }
}
