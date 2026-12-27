//! End-to-end tests for uninstalling packages deleted from heimdal.yaml.
//! `brew` is a stub script on a private PATH, so nothing real is touched.
#![cfg(unix)]

use assert_cmd::Command;
use assert_fs::prelude::*;
use assert_fs::TempDir;
use predicates::prelude::*;
use predicates::str::contains;
use std::os::unix::fs::PermissionsExt;

/// Keeps installed formulae in `$HOME/formulae`; `needed` can't be removed.
const BREW: &str = r#"#!/bin/sh
db="$HOME/formulae"
case "$1 $2" in
  "--version "*) echo "Homebrew 5" ;;
  "list --formula") cat "$db" ;;
  "list --cask") ;;
  "uninstall --formula")
    if [ "$3" = needed ]; then
      echo "Error: Refusing to uninstall needed because it is required by x" >&2; exit 1
    fi
    grep -vx "$3" "$db" > "$db.new"; mv "$db.new" "$db" ;;
  "install "*) echo "$2" >> "$db" ;;
  *) exit 1 ;;
esac
"#;

fn setup(yaml_packages: &str, recorded: &str, installed: &str) -> TempDir {
    let home = TempDir::new().unwrap();
    let dots = home.child("dots");
    dots.create_dir_all().unwrap();
    write_config(&home, yaml_packages);
    home.child("formulae").write_str(installed).unwrap();
    let brew = home.child("bin/brew");
    brew.write_str(BREW).unwrap();
    std::fs::set_permissions(brew.path(), std::fs::Permissions::from_mode(0o755)).unwrap();
    home.child(".heimdal/state.json")
        .write_str(&format!(
            r#"{{"version":1,"machine_id":"m","hostname":"h","username":"u","os":"linux",
            "active_profile":"default","dotfiles_path":"{}","repo_url":"x",
            "last_apply":null,"last_sync":null,"heimdal_version":"3.0.0",
            "package_inventory":{{"homebrew":{{"identifiers":[{}]}}}}}}"#,
            dots.path().display(),
            recorded
        ))
        .unwrap();
    home
}

fn write_config(home: &TempDir, packages: &str) {
    home.child("dots/heimdal.yaml")
        .write_str(&format!(
            "heimdal: {{ version: \"1\" }}\nhistory: {{ enabled: false, sync: false }}\n\
             profiles:\n  default:\n    dotfiles: [.vimrc]\n    packages: {packages}\n"
        ))
        .unwrap();
    home.child("dots/.vimrc").write_str("x").unwrap();
}

fn heimdal(home: &TempDir, args: &[&str]) -> assert_cmd::assert::Assert {
    Command::cargo_bin("heimdal")
        .unwrap()
        .args(args)
        .env("HOME", home.path())
        .env(
            "PATH",
            format!("{}:/usr/bin:/bin", home.path().join("bin").display()),
        )
        .assert()
}

fn installed(home: &TempDir) -> String {
    std::fs::read_to_string(home.path().join("formulae")).unwrap()
}

fn recorded(home: &TempDir) -> String {
    let s = std::fs::read_to_string(home.path().join(".heimdal/state.json")).unwrap();
    let v: serde_json::Value = serde_json::from_str(&s).unwrap();
    v["package_inventory"]["homebrew"]["identifiers"].to_string()
}

#[test]
fn prune_removes_only_recorded_packages_deleted_from_config() {
    let home = setup(
        "{ homebrew: [git] }",
        r#""git","tmux""#,
        "git\ntmux\nmine\n",
    );
    heimdal(&home, &["apply", "--prune"])
        .success()
        .stdout(contains("- tmux"));
    assert_eq!(installed(&home), "git\nmine\n");
    assert_eq!(recorded(&home), r#"["git"]"#);
}

#[test]
fn default_mode_without_a_terminal_only_lists() {
    let home = setup("{ homebrew: [git] }", r#""git","tmux""#, "git\ntmux\n");
    heimdal(&home, &["apply"])
        .success()
        .stdout(contains("tmux").and(contains("--prune")));
    assert_eq!(installed(&home), "git\ntmux\n");
    assert_eq!(recorded(&home), r#"["git","tmux"]"#);
}

#[test]
fn dry_run_and_no_prune_change_nothing() {
    let home = setup("{ homebrew: [git] }", r#""git","tmux""#, "git\ntmux\n");
    heimdal(&home, &["apply", "--prune", "--dry-run"])
        .success()
        .stdout(contains("Preview").and(contains("- tmux")));
    heimdal(&home, &["apply", "--no-prune"])
        .success()
        .stdout(contains("tmux").not());
    assert_eq!(installed(&home), "git\ntmux\n");
}

#[test]
fn mistyped_key_blocks_removal() {
    let home = setup("{ homebrw: [git, tmux] }", r#""git","tmux""#, "git\ntmux\n");
    heimdal(&home, &["apply", "--prune"])
        .success()
        .stderr(contains("homebrw"));
    assert_eq!(installed(&home), "git\ntmux\n");
}

#[test]
fn package_needed_by_another_is_kept() {
    let home = setup("{ homebrew: [git] }", r#""git","needed""#, "git\nneeded\n");
    heimdal(&home, &["apply", "--prune"])
        .success()
        .stdout(contains("kept needed"));
    assert_eq!(installed(&home), "git\nneeded\n");
}

/// Also the regression test for `sync` failing on its own lock.
#[test]
fn sync_pulls_a_deletion_and_removes_the_package() {
    let home = setup(
        "{ homebrew: [git, tmux] }\nprune: auto",
        r#""git","tmux""#,
        "git\ntmux\n",
    );
    let git = |dir: &str, args: &[&str]| {
        let ok = std::process::Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
            .args(args)
            .current_dir(home.path().join(dir))
            .env("HOME", home.path())
            .status()
            .unwrap()
            .success();
        assert!(ok, "git {args:?}");
    };
    git("dots", &["init", "-q", "-b", "main"]);
    git("dots", &["add", "-A"]);
    git("dots", &["commit", "-qm", "one"]);
    git(".", &["clone", "-q", "--bare", "dots", "remote.git"]);
    git("dots", &["remote", "add", "origin", "../remote.git"]);
    git("dots", &["fetch", "-q"]);
    git("dots", &["branch", "-q", "-u", "origin/main"]);
    // Another machine deletes tmux and pushes.
    write_config(&home, "{ homebrew: [git] }\nprune: auto");
    git("dots", &["commit", "-qam", "drop tmux"]);
    git("dots", &["push", "-q", "origin", "main"]);
    git("dots", &["reset", "-q", "--hard", "HEAD~1"]);

    heimdal(&home, &["sync"])
        .success()
        .stdout(contains("- tmux").and(contains("Sync complete")));
    assert_eq!(installed(&home), "git\n");
    // sync's final save must keep what apply recorded.
    assert_eq!(recorded(&home), r#"["git"]"#);
    let state = std::fs::read_to_string(home.path().join(".heimdal/state.json")).unwrap();
    let state: serde_json::Value = serde_json::from_str(&state).unwrap();
    assert!(!state["last_apply"].is_null() && !state["last_sync"].is_null());
}

/// `off` is left out by a condition, `gone` is commented out.
#[test]
fn lua_config_keeps_packages_it_still_mentions() {
    let home = setup("{}", r#""git","off","gone""#, "git\noff\ngone\n");
    std::fs::remove_file(home.path().join("dots/heimdal.yaml")).unwrap();
    home.child("dots/heimdal.lua")
        .write_str(
            "return { heimdal = { version = '1' }, prune = 'auto', profiles = { default = {\n\
             dotfiles = { '.vimrc' },\n\
             packages = { homebrew = { 'git', heimdal.os == 'plan9' and 'off' --[[, 'gone']] } },\n\
             } } }",
        )
        .unwrap();
    heimdal(&home, &["apply"])
        .success()
        .stdout(contains("- gone").and(contains("no longer in heimdal.lua")));
    assert_eq!(installed(&home), "git\noff\n");
}
