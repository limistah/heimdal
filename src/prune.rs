//! Uninstall packages that were deleted from `heimdal.yaml`.
//!
//! `heimdal apply` records every package it manages in
//! `State::package_inventory`. On each run that record is compared with the
//! config, and anything recorded but no longer declared is offered for removal.
//!
//! Safety rules:
//! - Only packages in heimdal's own record are considered, never the rest of
//!   what is installed on the machine.
//! - A package counts as deleted only when *no* profile declares it, so
//!   switching profiles doesn't uninstall anything.
//! - Nothing is removed while `heimdal.yaml` contains unrecognized keys: a
//!   typo such as `homebrew_cask:` would otherwise look like every cask had
//!   been deleted.
//! - `heimdal.lua` can leave a package out on this machine only. A package
//!   counts as deleted there once its name is gone from the file itself.
//! - Uninstall commands are ones that refuse when another package still
//!   depends on the target, rather than removing the dependents as well.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::IsTerminal;

use colored::Colorize;

use crate::config::{ConfigFile, HeimdalConfig, PruneMode};
use crate::packages::{capture_stdout, install_one, InstallOutcome, WorkItem};
use crate::state::{PackageInventoryEntry, State};

type Inventory = BTreeMap<String, PackageInventoryEntry>;
type Installed = HashMap<String, HashSet<String>>;

/// What to do about recorded packages that are no longer declared, as
/// `(manager_field, recorded identifier)` pairs.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct PrunePlan {
    /// Still installed: uninstall.
    pub remove: Vec<(String, String)>,
    /// Already gone (or superseded): just drop from the record.
    pub forget: Vec<(String, String)>,
    /// `go install` binaries, which have no uninstall command.
    pub manual: Vec<(String, String)>,
}

/// The name a package manager uses for `id`, without a tap prefix or version:
/// `brew list` prints `ketch` for `owner/tap/ketch`, npm prints `typescript`
/// for `typescript@5`.
fn bare_name<'a>(field: &str, id: &'a str) -> &'a str {
    match field {
        "homebrew" | "homebrew_casks" => crate::packages::listed_name(field, id),
        // Skip index 0 so scoped npm names (`@scope/pkg`) stay intact.
        "npm" | "cargo" | "go" => match id.rfind('@') {
            Some(i) if i > 0 => &id[..i],
            _ => id,
        },
        "pip" => id
            .split(['=', '<', '>', '~', '!', '['])
            .next()
            .unwrap_or(id),
        _ => id,
    }
}

/// Bare names declared for `field` anywhere in the config, in any profile.
fn declared_names(config: &HeimdalConfig, field: &str) -> HashSet<String> {
    let package_maps =
        std::iter::once(&config.packages).chain(config.profiles.values().map(|p| &p.packages));
    let toolchain_maps =
        std::iter::once(&config.toolchains).chain(config.profiles.values().map(|p| &p.toolchains));

    let mut ids: Vec<String> = Vec::new();
    for pkgs in package_maps {
        ids.extend(
            crate::packages::get_manager_packages(field, pkgs)
                .into_iter()
                .map(|(id, _)| id),
        );
        ids.extend(pkgs.common.iter().map(|c| c.resolve(field)));
    }
    for tc in toolchain_maps {
        ids.extend(crate::toolchains::get_toolchain_packages(field, tc));
    }
    ids.iter()
        .map(|id| bare_name(field, id).to_string())
        .collect()
}

/// Recorded packages no profile declares any more. `mentioned` are names to
/// keep anyway; see [`ConfigFile::mentioned`].
fn undeclared(
    config: &HeimdalConfig,
    mentioned: &HashSet<String>,
    inventory: &Inventory,
) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for (field, entry) in inventory {
        let declared = declared_names(config, field);
        for id in &entry.identifiers {
            // The bare name can appear without its tap or version.
            let bare = bare_name(field, id);
            let written =
                mentioned.contains(id) || mentioned.iter().any(|m| bare_name(field, m) == bare);
            if !declared.contains(bare) && !written {
                out.push((field.clone(), id.clone()));
            }
        }
    }
    out
}

/// Sort undeclared packages by what should happen to them. A manager with no
/// (or an empty) entry in `installed` is unavailable or its query failed, so
/// its packages are left alone rather than assumed gone.
pub fn plan(undeclared: Vec<(String, String)>, installed: &Installed) -> PrunePlan {
    let mut plan = PrunePlan::default();
    for (field, id) in undeclared {
        if field == "go" {
            plan.manual.push((field, id));
            continue;
        }
        match installed.get(&field) {
            Some(set) if !set.is_empty() => {
                if set.contains(bare_name(&field, &id)) {
                    plan.remove.push((field, id));
                } else {
                    plan.forget.push((field, id));
                }
            }
            _ => {}
        }
    }
    plan
}

/// Query only the managers that have something to remove, so an unchanged
/// config costs nothing.
fn query_installed_for(undeclared: &[(String, String)]) -> Installed {
    let fields: HashSet<&str> = undeclared.iter().map(|(f, _)| f.as_str()).collect();
    let mut installed = Installed::new();
    for m in crate::packages::all_managers() {
        if fields.contains(m.field_name()) && m.is_available() {
            installed.insert(m.field_name().to_string(), m.installed());
        }
    }
    for m in crate::toolchains::all_managers() {
        if fields.contains(m.field_name()) && m.is_available() {
            installed.insert(m.field_name().to_string(), m.installed());
        }
    }
    installed
}

/// Packages deleted from the config that are still installed.
pub fn pending(file: &ConfigFile, config: &HeimdalConfig, state: &State) -> PrunePlan {
    let undeclared = undeclared(config, &file.mentioned(), &state.package_inventory);
    if undeclared.is_empty() {
        return PrunePlan::default();
    }
    let installed = query_installed_for(&undeclared);
    plan(undeclared, &installed)
}

/// Uninstall command for `field`: `(cmd, args, needs_root)`.
///
/// dpkg/rpm are used directly instead of apt-get/dnf because those would also
/// remove every package that depends on the target.
fn uninstall_cmd(field: &str) -> Option<(&'static str, &'static [&'static str], bool)> {
    // Homebrew's autoremove would take declared formulae along if they first
    // arrived as a dependency.
    const NO_AUTOREMOVE: &str = "HOMEBREW_NO_AUTOREMOVE=1";
    Some(match field {
        "homebrew" => (
            "env",
            &[NO_AUTOREMOVE, "brew", "uninstall", "--formula"],
            false,
        ),
        "homebrew_casks" => (
            "env",
            &[NO_AUTOREMOVE, "brew", "uninstall", "--cask"],
            false,
        ),
        "apt" => ("dpkg", &["--remove"], true),
        "dnf" => ("rpm", &["-e"], true),
        "pacman" => ("pacman", &["-R", "--noconfirm"], true),
        "apk" => ("apk", &["del"], true),
        "mas" => ("mas", &["uninstall"], true),
        "npm" => ("npm", &["uninstall", "-g"], false),
        "cargo" => ("cargo", &["uninstall"], false),
        "gem" => ("gem", &["uninstall", "--all", "--executables"], false),
        "pip" => ("pipx", &["uninstall"], false),
        _ => return None,
    })
}

/// Whether an uninstall was refused because something else needs the package.
fn is_still_required(msg: &str) -> bool {
    [
        "Refusing to uninstall",               // brew
        "dependency problems prevent removal", // dpkg
        "Failed dependencies",                 // rpm
        "breaks dependency",                   // pacman
    ]
    .iter()
    .any(|s| msg.contains(s))
}

fn kept(name: &str) -> String {
    format!("kept {name}: another installed package needs it")
}

fn label((field, id): &(String, String), app_names: &HashMap<String, String>) -> String {
    match app_names.get(id) {
        Some(name) if field == "mas" => format!("{name} ({field} {id})"),
        _ => format!("{id} ({field})"),
    }
}

/// App Store id -> name, so prompts don't show bare numbers.
fn app_names(plan: &PrunePlan) -> HashMap<String, String> {
    if !plan.remove.iter().any(|(f, _)| f == "mas") {
        return HashMap::new();
    }
    capture_stdout("mas", &["list"])
        .unwrap_or_default()
        .lines()
        .filter_map(|l| l.trim().split_once(char::is_whitespace))
        .map(|(id, rest)| {
            let name = rest.rsplit_once('(').map_or(rest, |(n, _)| n);
            (id.to_string(), name.trim().to_string())
        })
        .collect()
}

/// Compare the record with the config and uninstall what was deleted.
/// Updates `state`; the caller saves it.
pub fn run(
    file: &ConfigFile,
    config: &HeimdalConfig,
    mode: PruneMode,
    dry_run: bool,
    stage: &crate::progress::StageBar,
    state: &mut State,
) -> InstallOutcome {
    use crate::utils::{info, warning};

    let mut outcome = InstallOutcome::default();
    if mode == PruneMode::Off {
        return outcome;
    }
    let plan = pending(file, config, state);
    if plan == PrunePlan::default() {
        return outcome;
    }

    let unknown = file.unknown_keys(config);
    if !unknown.is_empty() {
        stage.suspend(|| {
            warning(&format!(
                "Not removing deleted packages: {} has unrecognized key(s): {}. \
                 Fix or remove them first.",
                file.name(),
                unknown.join(", ")
            ))
        });
        return outcome;
    }

    if !dry_run {
        for (field, id) in plan.forget.iter().chain(&plan.manual) {
            state.forget_installed(field, id);
        }
        for (_, id) in &plan.manual {
            stage.suspend(|| {
                warning(&format!(
                    "'{id}' was deleted from {}, but Go has no uninstall command. \
                     Delete its binary from your Go bin directory.",
                    file.name()
                ))
            });
        }
    }
    if plan.remove.is_empty() {
        return outcome;
    }

    let names = app_names(&plan);
    let why = &format!("no longer in {}", file.name());
    if dry_run {
        for item in &plan.remove {
            stage.removed(&label(item, &names), why);
        }
        return outcome;
    }
    let proceed = mode == PruneMode::Auto
        || stage.suspend(|| {
            info(&format!("Still installed, but {why}:"));
            for item in &plan.remove {
                info(&format!("  {}", label(item, &names)));
            }
            if !std::io::stdin().is_terminal() {
                info("Not removed: no terminal to ask in. Use --prune, or set `prune: auto`.");
                return false;
            }
            crate::utils::confirm("Uninstall them?")
        });
    if !proceed {
        return outcome;
    }

    let mut queue: Vec<((String, String), WorkItem)> = plan
        .remove
        .into_iter()
        .filter_map(|(field, id)| {
            let (cmd, args, needs_root) = uninstall_cmd(&field)?;
            let item = WorkItem {
                cmd: cmd.to_string(),
                args: args.iter().map(|a| a.to_string()).collect(),
                pkg: bare_name(&field, &id).to_string(),
                manager_field: field.clone(),
                display_name: id.clone(),
                dry_run: false,
                needs_root,
            };
            Some(((field, id), item))
        })
        .collect();

    let mut _sudo_session = None;
    if crate::privilege::needs_auth(
        queue
            .iter()
            .map(|(_, w)| (w.needs_root, w.manager_field.as_str())),
    ) {
        // On failure the root-only removals fail on their own with a clear
        // "needs administrator rights" message.
        if let crate::privilege::Auth::Session(s) = crate::privilege::acquire(stage) {
            _sudo_session = Some(s);
        }
    }

    // One at a time, repeating while progress is made: if A depends on B and
    // both were deleted, B is refused until A is gone.
    loop {
        let before = queue.len();
        let mut refused = Vec::new();
        for (key, item) in queue {
            stage.set_message(format!("removing {}", item.display_name));
            let result = install_one(&item);
            let message = result.message.unwrap_or_default();
            if result.success {
                state.forget_installed(&key.0, &key.1);
                // `apk del` succeeds but leaves the package in place when
                // something depends on it; apk then drops it by itself once
                // nothing does, so there is nothing left to track.
                if result.output.contains("not removed due to") {
                    stage.note(kept(&label(&key, &names)));
                    continue;
                }
                stage.removed(&label(&key, &names), why);
                outcome.removed.push(key);
            } else if is_still_required(&message) {
                refused.push((key, item));
            } else {
                stage.println(format!("{} {}", "✗".red(), label(&key, &names)));
                outcome.failed.push(crate::progress::FailedPackage {
                    name: item.display_name,
                    reason: format!("uninstall failed: {message}"),
                    manager: item.manager_field,
                    output: result.output,
                });
            }
        }
        if refused.is_empty() || refused.len() == before {
            for (key, _) in &refused {
                stage.note(kept(&label(key, &names)));
            }
            break;
        }
        queue = refused;
    }
    outcome
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(yaml: &str) -> HeimdalConfig {
        serde_yaml_ng::from_str(yaml).unwrap()
    }

    fn inventory(items: &[(&str, &[&str])]) -> Inventory {
        items
            .iter()
            .map(|(f, ids)| {
                let entry = PackageInventoryEntry {
                    identifiers: ids.iter().map(|s| s.to_string()).collect(),
                    updated_at: None,
                };
                (f.to_string(), entry)
            })
            .collect()
    }

    fn pairs(items: &[(&str, &str)]) -> Vec<(String, String)> {
        items
            .iter()
            .map(|(a, b)| (a.to_string(), b.to_string()))
            .collect()
    }

    const BASE: &str = r#"
heimdal: { version: "1" }
packages:
  common: [zsh, { default: docker, apt: docker-ce }]
profiles:
  work:
    packages: { homebrew: [git, owner/tap/ketch], mas: [{ id: 42, name: Slack }] }
    toolchains: { npm: ["typescript@5", "@scope/cli"], go: ["example.com/x@v2"] }
  personal:
    packages: { homebrew_casks: [notion] }
"#;

    #[test]
    fn declared_in_any_profile_or_common_is_kept() {
        let inv = inventory(&[
            ("homebrew", &["git", "zsh"]),
            ("homebrew_casks", &["notion"]),
            ("apt", &["docker-ce"]),
            ("mas", &["42"]),
        ]);
        assert!(undeclared(&config(BASE), &HashSet::new(), &inv).is_empty());
    }

    #[test]
    fn deleted_packages_are_found() {
        let inv = inventory(&[
            ("homebrew", &["git", "tmux"]),
            ("homebrew_casks", &["codex"]),
        ]);
        assert_eq!(
            undeclared(&config(BASE), &HashSet::new(), &inv),
            pairs(&[("homebrew", "tmux"), ("homebrew_casks", "codex")])
        );
    }

    #[test]
    fn packages_a_lua_config_mentions_are_kept() {
        let inv = inventory(&[
            ("homebrew", &["awscli", "owner/tap/x", "tmux"]),
            ("mas", &["7"]),
        ]);
        let text = "work and 'awscli', 'x', { id = 7 } -- 'tmux'";
        assert_eq!(
            undeclared(&config(BASE), &crate::lua_config::names_in(text), &inv),
            pairs(&[("homebrew", "tmux")])
        );
    }

    #[test]
    fn tap_prefix_and_version_changes_are_not_deletions() {
        let inv = inventory(&[
            ("homebrew", &["ketch"]),
            ("npm", &["typescript", "@scope/cli"]),
            ("go", &["example.com/x@v1"]),
        ]);
        assert!(undeclared(&config(BASE), &HashSet::new(), &inv).is_empty());
    }

    #[test]
    fn plan_only_removes_what_is_really_installed() {
        let installed = HashMap::from([
            ("homebrew".to_string(), HashSet::from(["ketch".to_string()])),
            ("npm".to_string(), HashSet::new()), // query failed
        ]);
        let got = plan(
            pairs(&[
                ("homebrew", "owner/tap/ketch"),
                ("homebrew", "gone"),
                ("npm", "left-alone"),
                ("apt", "manager-missing"),
                ("go", "example.com/y@latest"),
            ]),
            &installed,
        );
        assert_eq!(got.remove, pairs(&[("homebrew", "owner/tap/ketch")]));
        assert_eq!(got.forget, pairs(&[("homebrew", "gone")]));
        assert_eq!(got.manual, pairs(&[("go", "example.com/y@latest")]));
    }

    #[test]
    fn every_manager_has_an_uninstall_command() {
        for m in crate::packages::all_managers() {
            assert!(uninstall_cmd(m.field_name()).is_some(), "{}", m.name());
        }
        for m in crate::toolchains::all_managers() {
            if m.field_name() != "go" {
                assert!(uninstall_cmd(m.field_name()).is_some(), "{}", m.name());
            }
        }
    }
}
