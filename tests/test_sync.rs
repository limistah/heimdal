use assert_cmd::Command;
use assert_fs::prelude::*;
use predicates::str::contains;

mod common;

fn git(dir: &std::path::Path, args: &[&str]) {
    let ok = std::process::Command::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args(args)
        .current_dir(dir)
        .status()
        .unwrap()
        .success();
    assert!(ok, "git {args:?}");
}

/// `sync` holds the process lock while it runs apply, so apply must not try to
/// take the lock again; and sync's final save must keep what apply saved.
#[test]
fn sync_runs_apply_and_keeps_its_state() {
    let home = common::setup_home("default");
    let dots = home.child(".dotfiles");
    dots.child("heimdal.yaml")
        .write_str(
            "heimdal: { version: \"1\" }\nhistory: { enabled: false, sync: false }\n\
             profiles:\n  default:\n    dotfiles: [.vimrc]\n",
        )
        .unwrap();
    git(dots.path(), &["init", "-q", "-b", "main"]);
    git(dots.path(), &["add", "-A"]);
    git(dots.path(), &["commit", "-qm", "init"]);
    git(
        home.path(),
        &["clone", "-q", "--bare", ".dotfiles", "remote.git"],
    );
    git(dots.path(), &["remote", "add", "origin", "../remote.git"]);
    git(dots.path(), &["fetch", "-q"]);
    git(dots.path(), &["branch", "-q", "-u", "origin/main"]);

    Command::cargo_bin("heimdal")
        .unwrap()
        .arg("sync")
        .env("HOME", home.path())
        .assert()
        .success()
        .stdout(contains("Sync complete"));

    assert!(home.path().join(".vimrc").is_symlink());
    assert!(!home.path().join(".heimdal/heimdal.lock").exists());
    let state = std::fs::read_to_string(home.path().join(".heimdal/state.json")).unwrap();
    let state: serde_json::Value = serde_json::from_str(&state).unwrap();
    assert!(!state["last_apply"].is_null(), "apply's save was lost");
    assert!(!state["last_sync"].is_null());
}
