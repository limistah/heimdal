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

const HOOKS: &str = r#"
local function sync_plugins(run)
  if run.changed(".config/nvim") then
    run.sh("echo synced >> ~/log")
  end
end
return {
  heimdal = { version = "1" },
  profiles = { default = {
    dotfiles = { ".vimrc" },
    hooks = { post_apply = {
      sync_plugins,
      function(run)
        assert(run.sh("echo one; echo err >&2; echo two") == "one\ntwo")
      end,
    } },
  } },
}
"#;

#[test]
fn hook_functions_run_only_when_something_changed() {
    let home = setup(HOOKS);
    let nvim = home.child(".dotfiles/.config/nvim/init.lua");
    nvim.write_str("1").unwrap();
    let log = home.child("log");

    heimdal(&home, &["apply", "--dry-run"])
        .success()
        .stdout(contains("would run the function at heimdal.lua:2"));
    log.assert(predicate::path::missing());

    heimdal(&home, &["apply"])
        .success()
        .stdout(contains("✓ echo synced"));
    heimdal(&home, &["apply"])
        .success()
        .stdout(contains("echo synced").not());
    log.assert("synced\n");

    nvim.write_str("2").unwrap();
    heimdal(&home, &["apply"]).success();
    log.assert("synced\nsynced\n");
}

#[test]
fn a_failed_hook_function_is_retried() {
    let home = setup(&HOOKS.replace("echo synced", "test -e ~/ok && echo synced"));
    let apply = || heimdal(&home, &["apply"]);
    apply().failure().stderr(
        contains("post_apply hook at heimdal.lua:2 failed").and(contains("failed (exit 1)")),
    );
    home.child("ok").write_str("").unwrap();
    apply().success();
    home.child("log").assert("synced\n");
}

#[test]
fn functions_are_only_for_hooks() {
    let home = setup(
        "return { heimdal = { version = '1' }, profiles = { default = { ignore = { print } } } }",
    );
    heimdal(&home, &["validate"])
        .failure()
        .stderr(contains("profiles.default.ignore[1] is a function"));
}

#[test]
fn converts_yaml_and_keeps_working() {
    let home = common::setup_home("default");
    let yaml = home.child(".dotfiles/heimdal.yaml");
    yaml.write_str("# mine\nheimdal:\n  version: \"1\"\nprofiles:\n  default:\n    dotfiles:\n      - .vimrc # vim\n")
        .unwrap();
    heimdal(&home, &["config", "convert", "--preview"])
        .success()
        .stdout(contains("\".vimrc\", -- vim"));
    assert!(yaml.path().exists());

    heimdal(&home, &["config", "convert"]).success();
    assert!(!yaml.path().exists());
    let backups = home.path().join(".heimdal/backups/.dotfiles");
    assert_eq!(std::fs::read_dir(backups).unwrap().count(), 1);
    heimdal(&home, &["apply"]).success();
    assert!(home.path().join(".vimrc").is_symlink());
    heimdal(&home, &["config", "convert"])
        .failure()
        .stderr(contains("already heimdal.lua"));
}
