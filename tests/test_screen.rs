//! What `heimdal apply` leaves on a real terminal.
//!
//! heimdal runs in a pseudo-terminal and its output, cursor movements and all,
//! is replayed into an emulated screen, which must match exactly. That catches
//! lines that are repeated, overwritten or lost.
#![cfg(unix)]

use assert_fs::prelude::*;
use assert_fs::TempDir;
use std::io::Read;
use std::os::fd::{FromRawFd, OwnedFd};
use std::os::unix::fs::PermissionsExt;
use std::process::{Command, Stdio};

/// Installs whatever it's asked to, except `broken`.
const BREW: &str = r#"#!/bin/sh
case "$1 $2" in
  "--version "*) echo "Homebrew 5" ;;
  "list --formula") echo git ;;
  "list --cask") ;;
  "install broken") echo "Error: no bottle available" >&2; exit 1 ;;
  "install "*) sleep 0.3 ;;
esac
"#;

fn setup(yaml: &str) -> TempDir {
    let home = TempDir::new().unwrap();
    let brew = home.child("bin/brew");
    brew.write_str(BREW).unwrap();
    std::fs::set_permissions(brew.path(), std::fs::Permissions::from_mode(0o755)).unwrap();
    home.child("dots/.vimrc").write_str("x").unwrap();
    home.child("dots/.zshrc").write_str("x").unwrap();
    home.child("dots/t.tmpl")
        .write_str("made by heimdal")
        .unwrap();
    home.child("dots/heimdal.yaml").write_str(yaml).unwrap();
    home.child(".heimdal/state.json")
        .write_str(&format!(
            r#"{{"version":1,"machine_id":"m","hostname":"h","username":"u","os":"linux",
            "active_profile":"default","dotfiles_path":"{}","repo_url":"x",
            "last_apply":null,"last_sync":null,"heimdal_version":"3.0.0"}}"#,
            home.child("dots").path().display()
        ))
        .unwrap();
    home
}

fn open_pty(rows: u16, cols: u16) -> (std::fs::File, OwnedFd) {
    let (mut master, mut slave) = (0, 0);
    let mut size = libc::winsize {
        ws_row: rows,
        ws_col: cols,
        ws_xpixel: 0,
        ws_ypixel: 0,
    };
    // SAFETY: the out-pointers are valid, and the returned descriptors are
    // owned by nothing else.
    unsafe {
        let rc = libc::openpty(
            &mut master,
            &mut slave,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            // Linux wants a const pointer here, macOS a mutable one.
            &raw mut size,
        );
        assert_eq!(rc, 0, "openpty failed");
        (
            std::fs::File::from_raw_fd(master),
            OwnedFd::from_raw_fd(slave),
        )
    }
}

/// Run heimdal on a terminal; returns the final screen and the exit status.
/// Times and log names are replaced, as they differ between runs.
fn screen(home: &TempDir, cols: u16, args: &[&str]) -> (String, bool) {
    let (mut master, slave) = open_pty(60, cols);
    let mut child = Command::new(env!("CARGO_BIN_EXE_heimdal"))
        .args(args)
        .env("HOME", home.path())
        .env("TERM", "xterm-256color")
        .env(
            "PATH",
            format!("{}:/usr/bin:/bin", home.path().join("bin").display()),
        )
        .stdin(slave.try_clone().unwrap())
        .stdout(slave.try_clone().unwrap())
        .stderr(Stdio::from(slave))
        .spawn()
        .unwrap();
    let mut parser = vt100::Parser::new(60, cols, 0);
    let mut buf = [0; 4096];
    // Linux reports an error rather than end-of-file once the child is gone.
    while let Ok(n @ 1..) = master.read(&mut buf) {
        parser.process(&buf[..n]);
    }
    let ok = child.wait().unwrap().success();
    (normalize(&parser.screen().contents()), ok)
}

fn normalize(text: &str) -> String {
    let time = regex::Regex::new(r"\b\d+(\.\d)?s\b").unwrap();
    let log = regex::Regex::new(r"install-[\d-]+\.log").unwrap();
    let text = time.replace_all(text, "TIME");
    let text = log.replace_all(&text, "install.log");
    let lines: Vec<&str> = text.lines().map(str::trim_end).collect();
    lines.join("\n").trim_end().to_string()
}

const BASE: &str = r#"
heimdal: { version: "1" }
profiles:
  default:
    dotfiles: [.vimrc]
    packages: { homebrew: [git, jq, tree] }
    templates: [{ src: t.tmpl, dest: ~/.made }]
    hooks: { pre_apply: ["echo one; echo two; sleep 0.2"] }
"#;

#[test]
fn changes_then_up_to_date() {
    let home = setup(&BASE.replace("[git, jq, tree]", "[git, jq]"));
    let (text, ok) = screen(&home, 80, &["apply"]);
    assert!(ok);
    assert_eq!(
        text,
        "\
Pre-apply hooks
  ✓ echo one; echo two; sleep 0.2

Packages
  + jq

Dotfiles
  + ~/.vimrc
  + ~/.made         from template

✓ Done in TIME · 3 changes, 1 already up to date"
    );

    std::fs::write(home.path().join("dots/heimdal.yaml"), {
        BASE.replace("[git, jq, tree]", "[git]").replace(
            "    hooks: { pre_apply: [\"echo one; echo two; sleep 0.2\"] }\n",
            "",
        )
    })
    .unwrap();
    let (text, ok) = screen(&home, 80, &["apply"]);
    assert!(ok);
    assert_eq!(
        text,
        "✓ Everything is up to date · 1 package, 1 dotfile, 1 template (TIME)"
    );
}

/// Every message that used to corrupt the display, in one run.
#[test]
fn problems_are_listed_last_and_nothing_is_lost() {
    let yaml = r#"
heimdal: { version: "1" }
oops: 1
profiles:
  default:
    dotfiles: [.vimrc, .zshrc]
    packages: { homebrew: [git, broken] }
    templates: [{ src: nope.tmpl, dest: ~/.nope }]
    hooks:
      pre_apply: [{ command: "echo bad; exit 3", fail_on_error: false }]
      post_apply: ["touch ~/ran"]
"#;
    let home = setup(yaml);
    home.child(".zshrc").write_str("mine").unwrap();
    let (text, ok) = screen(&home, 80, &["apply"]);
    assert!(!ok);
    let missing = home.path().join("dots/nope.tmpl");
    for part in [
        "Pre-apply hooks\n  ✗ echo bad; exit 3 (exit 3)\n      bad\n  · failure ignored",
        "\nPackages\n  ✗ broken\n",
        "\nDotfiles\n  + ~/.vimrc\n  ✗ ~/.zshrc\n  ✗ ~/.nope\n",
        "\nPost-apply hooks\n  · not run, because some dotfiles couldn't be linked\n",
        "\n4 things need your attention\n  ! Unknown key 'oops' in heimdal.yaml\n",
        "\n  ✗ broken (homebrew)\n    Error: no bottle available\n    Full log: ~/.heimdal/logs/install.log\n",
        "\n  ✗ ~/.zshrc already exists and isn't linked to your dotfiles\n    Keep a copy and replace it:  heimdal apply --backup\n    Replace it:                  heimdal apply --force\n",
        "\n  ✗ ~/.nope (from nope.tmpl)\n    Cannot read template",
        "\n✗ Finished in TIME · 1 change, 4 problems, 1 already up to date",
    ] {
        assert_eq!(text.matches(part).count(), 1, "{part:?} in:\n{text}");
    }
    assert!(!missing.exists() && !home.path().join("ran").exists());
    assert_eq!(text.lines().last().unwrap().chars().next(), Some('✗'));
}

#[test]
fn preview_has_the_same_layout_and_changes_nothing() {
    let home = setup(BASE);
    let (text, ok) = screen(&home, 80, &["apply", "--dry-run"]);
    assert!(ok);
    let packages = |a: &str, b: &str| {
        format!(
            "\
ℹ Preview: nothing will be changed

Pre-apply hooks
  · would run echo one; echo two; sleep 0.2

Packages
  + {a}
  + {b}

Dotfiles
  + ~/.vimrc
  + ~/.made         from template

✓ Preview · 4 changes, 1 already up to date"
        )
    };
    // Previews run in parallel, so their order isn't fixed.
    assert!(
        text == packages("jq", "tree") || text == packages("tree", "jq"),
        "{text}"
    );
    assert!(!home.path().join(".vimrc").exists() && !home.path().join(".made").exists());
}

#[test]
fn narrow_terminal_does_not_repeat_lines() {
    let home = setup(BASE);
    let (text, _) = screen(&home, 30, &["apply"]);
    for line in ["Packages", "  + jq", "  + tree", "Dotfiles"] {
        assert_eq!(text.lines().filter(|l| *l == line).count(), 1, "{text}");
    }
}

/// Auto-sync logs used to be empty.
#[test]
fn piped_output_has_everything_but_the_live_line() {
    let home = setup(BASE);
    let out = Command::new(env!("CARGO_BIN_EXE_heimdal"))
        .arg("apply")
        .env("HOME", home.path())
        .env(
            "PATH",
            format!("{}:/usr/bin:/bin", home.path().join("bin").display()),
        )
        .output()
        .unwrap();
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(text.contains("Packages\n") && text.contains("+ jq") && text.contains("✓ Done in"));
    assert!(
        !text.contains('\u{1b}') && !text.contains("installing"),
        "{text}"
    );
}
