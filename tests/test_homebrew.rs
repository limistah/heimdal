//! End-to-end tests for how heimdal deals with Homebrew's quirks.
//! `brew` is a stub script on a private PATH that prints what the real one does.
#![cfg(unix)]

use assert_cmd::Command;
use assert_fs::prelude::*;
use assert_fs::TempDir;
use predicates::prelude::*;
use predicates::str::contains;
use std::os::unix::fs::PermissionsExt;

/// Keeps installed formulae in `$HOME/formulae` and logs installs to
/// `$HOME/installs`.
const BREW: &str = r#"#!/bin/sh
db="$HOME/formulae"
locked() {
  echo "Error: A \`brew install jq\` process has already locked /opt/homebrew/Cellar/oniguruma." >&2
  echo "Please wait for it to finish or terminate it to continue." >&2
  exit 1
}
[ "$1" = install ] && echo "$2" >> "$HOME/installs"
case "$1 $2" in
  "install --cask") touch "$HOME/app-installed" ;;
  "install next-to-app")
    for _ in 1 2 3 4 5 6 7 8 9 10; do [ -e "$HOME/app-installed" ] && exit 0; sleep 0.5; done
    echo "Error: the app had to wait" >&2; exit 1 ;;
  "install slow-"*)
    mkdir "$HOME/busy" 2>/dev/null || locked
    sleep 0.2; rmdir "$HOME/busy"; echo "$2" >> "$db" ;;
  "--version "*) echo "Homebrew 7" ;;
  "list --formula") cat "$db" ;;
  "list --cask") ;;
  "install golang")
    echo "Warning: go 1.26.0 is already installed and up-to-date." >&2
    echo "To reinstall 1.26.0, run:" >&2
    echo "  brew reinstall go" >&2 ;;
  "install slack") echo "Warning: Not upgrading slack, the latest version is already installed" >&2 ;;
  "install dependency") echo "Warning: dependency 1.0_1 is already installed and up-to-date." >&2 ;;
  "install locked-once")
    [ "$(grep -cx locked-once "$HOME/installs")" = 1 ] && locked
    echo "$2" >> "$db" ;;
  "install locked") locked ;;
  "install unpacked-once")
    if [ "$(grep -cx unpacked-once "$HOME/installs")" = 1 ]; then
      echo "✘ Bottle bzip2 (1.0.8)" >&2
      echo "Error: Bottle destination already exists: /opt/homebrew/var/homebrew/tmp/.cellar/bzip2/1.0.8" >&2
      exit 1
    fi
    echo "$2" >> "$db" ;;
  "install disabled")
    echo "==> Downloading Homebrew API data" >&2
    echo "✔︎ JSON API packages.arm64_golden_gate.jws.json" >&2
    echo "Warning: The following taps are not trusted:" >&2
    echo "  someone/tap" >&2
    echo "Error: disabled: it does not pass the macOS Gatekeeper check!" >&2
    echo "Error: disabled: it does not pass the macOS Gatekeeper check!" >&2
    exit 1 ;;
  "install "*) echo "$2" >> "$db" ;;
  *) exit 1 ;;
esac
"#;

fn setup(packages: &str, installed: &str) -> TempDir {
    let home = TempDir::new().unwrap();
    home.child("formulae").write_str(installed).unwrap();
    home.child("installs").write_str("").unwrap();
    home.child("dots/.vimrc").write_str("x").unwrap();
    home.child("dots/heimdal.yaml")
        .write_str(&format!(
            "heimdal: {{ version: \"1\" }}\nhistory: {{ enabled: false, sync: false }}\n\
             profiles:\n  default:\n    dotfiles: [.vimrc]\n    packages: {packages}\n"
        ))
        .unwrap();
    let brew = home.child("bin/brew");
    brew.write_str(BREW).unwrap();
    std::fs::set_permissions(brew.path(), std::fs::Permissions::from_mode(0o755)).unwrap();
    home.child(".heimdal/state.json")
        .write_str(&format!(
            r#"{{"version":1,"machine_id":"m","hostname":"h","username":"u","os":"linux",
            "active_profile":"default","dotfiles_path":"{}","repo_url":"x",
            "last_apply":null,"last_sync":null,"heimdal_version":"3.0.0"}}"#,
            home.path().join("dots").display(),
        ))
        .unwrap();
    home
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

fn read(home: &TempDir, file: &str) -> String {
    std::fs::read_to_string(home.path().join(file)).unwrap()
}

#[test]
fn package_from_a_tap_is_installed_once() {
    let home = setup("{ homebrew: [someone/tap/made-up] }", "made-up\n");
    heimdal(&home, &["apply"]).success();
    heimdal(&home, &["apply"])
        .success()
        .stdout(contains("Everything is up to date · 1 package"));
    assert_eq!(read(&home, "installs"), "");
    heimdal(&home, &["status", "--packages"])
        .success()
        .stdout(contains("made-up").not());
}

/// `brew list` shows `go`, and doesn't show `slack` among the formulae, so
/// heimdal can't tell before asking Homebrew.
#[test]
fn package_installed_under_another_name_or_kind_is_no_change() {
    let home = setup("{ homebrew: [golang, slack] }", "go\n");
    heimdal(&home, &["apply"]).success();
    heimdal(&home, &["apply"]).success().stdout(
        contains("· golang is already installed as go\n")
            .and(contains("· slack is already installed as a cask\n"))
            .and(contains("Everything is up to date · 2 packages")),
    );
}

/// Homebrew says "already installed" for this as well, but it wasn't before.
#[test]
fn package_that_came_with_another_is_a_change() {
    let home = setup("{ homebrew: [dependency] }", "");
    heimdal(&home, &["apply"])
        .success()
        .stdout(contains("+ dependency").and(contains("2 changes")));
}

#[test]
fn formulae_are_installed_one_at_a_time() {
    let home = setup("{ homebrew: [slow-a, slow-b, slow-c, slow-d, slow-e] }", "");
    heimdal(&home, &["apply"]).success();
    assert_eq!(read(&home, "formulae").lines().count(), 5);
    assert_eq!(read(&home, "installs").lines().count(), 5, "had to retry");
}

#[test]
fn apps_are_installed_next_to_formulae() {
    let home = setup("{ homebrew: [next-to-app], homebrew_casks: [app] }", "");
    heimdal(&home, &["apply"])
        .success()
        .stdout(contains("+ app").and(contains("+ next-to-app")));
}

#[test]
fn install_that_clashed_with_another_is_tried_again() {
    let home = setup("{ homebrew: [locked-once, unpacked-once, jq] }", "");
    heimdal(&home, &["apply"])
        .success()
        .stdout(contains("4 changes"));
    let installed = read(&home, "formulae");
    assert_eq!(installed.lines().count(), 3, "{installed}");
    assert!(installed.starts_with("jq\n"), "{installed}");
}

#[test]
fn install_that_keeps_clashing_fails_with_the_reason() {
    let home = setup("{ homebrew: [locked] }", "");
    heimdal(&home, &["apply"])
        .failure()
        .stderr(contains("process has already locked"));
    assert_eq!(read(&home, "installs"), "locked\nlocked\n");
}

#[test]
fn failure_shows_the_error_and_not_what_came_before() {
    let home = setup("{ homebrew: [disabled] }", "");
    heimdal(&home, &["apply"]).failure().stderr(
        contains("does not pass the macOS Gatekeeper check!")
            .count(1)
            .and(contains("Downloading").or(contains("trusted")).not()),
    );
}

#[test]
fn packages_for_another_system_are_not_missing() {
    let other = if cfg!(target_os = "macos") {
        "apt: [elsewhere]"
    } else {
        "mas: [{ name: elsewhere, id: 987654321 }]"
    };
    let home = setup(&format!("{{ homebrew: [git, jq], {other} }}"), "git\n");
    heimdal(&home, &["status", "--packages"])
        .success()
        .stdout(contains("- jq").and(contains("elsewhere").or(contains("987654321")).not()));
}
