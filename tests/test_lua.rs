//! `heimdal.lua` through the real program.

use assert_cmd::Command;
use assert_fs::prelude::*;
use assert_fs::TempDir;
use predicates::prelude::*;
use predicates::str::contains;

mod common;

fn setup(lua: &str) -> TempDir {
    let home = common::setup_home("default");
    std::fs::remove_file(home.path().join(".dotfiles/heimdal.yaml")).unwrap();
    home.child(".dotfiles/heimdal.lua").write_str(lua).unwrap();
    home
}

fn heimdal(home: &TempDir, args: &[&str]) -> assert_cmd::assert::Assert {
    Command::cargo_bin("heimdal")
        .unwrap()
        .args(args)
        .env("HOME", home.path())
        .assert()
}

const CONFIG: &str = r#"
return {
  heimdal = { version = "1" },
  profiles = { default = {
    dotfiles = heimdal.glob(".vim*"),
    hooks = { post_apply = { heimdal.exists("missing") and "touch ~/no", "touch ~/yes" } },
  } },
}
"#;

#[test]
fn applies_a_lua_config() {
    let home = setup(CONFIG);
    heimdal(&home, &["validate"]).success();
    heimdal(&home, &["apply"]).success();
    assert!(home.path().join(".vimrc").is_symlink());
    assert!(home.path().join("yes").exists());
    assert!(!home.path().join("no").exists());
    heimdal(&home, &["profile", "list"])
        .success()
        .stdout(contains("* default"));
}

#[test]
fn the_config_itself_is_never_linked() {
    let home = setup("return { heimdal = { version = '1' }, profiles = { default = {} } }");
    heimdal(&home, &["apply"]).success();
    assert!(home.path().join(".vimrc").is_symlink());
    assert!(!home.path().join("heimdal.lua").exists());
}

#[test]
fn reports_mistakes() {
    let home = setup(
        "return {\n  oops = 1,\n  heimdal = { version = '1' }, profiles = { default = {} } }",
    );
    heimdal(&home, &["validate"])
        .failure()
        .stderr(contains("Unknown key 'oops'"));
    heimdal(&setup("return {"), &["validate"])
        .failure()
        .stderr(contains("heimdal.lua:1:"));
}

#[test]
fn having_both_files_is_an_error() {
    let home = setup(CONFIG);
    home.child(".dotfiles/heimdal.yaml").write_str("").unwrap();
    heimdal(&home, &["apply"])
        .failure()
        .stderr(contains("both heimdal.yaml and heimdal.lua"));
}

#[test]
fn commands_never_rewrite_a_lua_config() {
    let home = setup(CONFIG);
    for (args, hint) in [
        (
            &["packages", "add", "jq", "--manager", "homebrew"][..],
            "Add this to profiles.default.packages.homebrew yourself:\n\n    \"jq\",",
        ),
        (
            &["packages", "add", "Slack", "--manager", "mas", "--id", "8"][..],
            "{ id = 8, name = \"Slack\" },",
        ),
        (
            &["profile", "create", "work", "--extends", "default"][..],
            "[\"work\"] = { extends = \"default\" },",
        ),
    ] {
        heimdal(&home, args)
            .failure()
            .stderr(contains("heimdal.lua is a program").and(contains(hint)));
    }
    home.child(".dotfiles/heimdal.lua").assert(CONFIG);
    assert!(!home.path().join(".dotfiles/heimdal.yaml.bak").exists());
}
