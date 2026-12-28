use assert_fs::prelude::*;
use assert_fs::TempDir;

/// Create a temp home directory with a minimal dotfiles setup.
#[allow(dead_code)]
pub fn setup_home(profile: &str) -> TempDir {
    let home = TempDir::new().unwrap();
    let dotfiles = home.child(".dotfiles");
    dotfiles.create_dir_all().unwrap();
    let heimdal_dir = home.child(".heimdal");
    heimdal_dir.create_dir_all().unwrap();

    let state_json = format!(
        r#"{{
        "version": 1,
        "machine_id": "test-machine-id",
        "hostname": "testhost",
        "username": "testuser",
        "os": "linux",
        "active_profile": "{}",
        "dotfiles_path": "{}",
        "repo_url": "https://example.com/dotfiles.git",
        "last_apply": null,
        "last_sync": null,
        "heimdal_version": "3.0.0"
    }}"#,
        profile,
        dotfiles.path().display()
    );
    heimdal_dir
        .child("state.json")
        .write_str(&state_json)
        .unwrap();

    dotfiles
        .child("heimdal.yaml")
        .write_str(&format!(
            "heimdal:\n  version: \"1\"\nprofiles:\n  {}:\n    dotfiles:\n      - .vimrc\n",
            profile
        ))
        .unwrap();

    dotfiles
        .child(".vimrc")
        .write_str("\" test vim config")
        .unwrap();
    home
}

/// Point this test process, and every `heimdal` it starts, at a throwaway home
/// directory with stub service managers, so tests never touch the developer's
/// real `~/.heimdal`, launchd agent, systemd timer or crontab. Call it first in
/// any test that doesn't pass its own `HOME`.
#[cfg(unix)]
#[allow(dead_code)]
pub fn isolate() {
    use std::os::unix::fs::PermissionsExt;
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        // Kept for the life of the process.
        let home = TempDir::new().unwrap().into_persistent();
        let stubs = [
            (
                "launchctl",
                "case \"$1\" in load) touch \"$HOME/.on\";; unload|remove) rm -f \"$HOME/.on\";; \
                 list) test -e \"$HOME/.on\";; esac",
            ),
            (
                "systemctl",
                "case \"$2\" in enable) touch \"$HOME/.on\";; disable) rm -f \"$HOME/.on\";; \
                 is-active) test -e \"$HOME/.on\";; esac",
            ),
            (
                "crontab",
                "case \"$1\" in -l) cat \"$HOME/.crontab\" 2>/dev/null;; -) cat > \"$HOME/.crontab\";; esac",
            ),
        ];
        for (name, body) in stubs {
            let stub = home.child("bin").child(name);
            stub.write_str(&format!("#!/bin/sh\n{body}\n")).unwrap();
            std::fs::set_permissions(stub.path(), std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let path = std::env::var("PATH").unwrap_or_default();
        std::env::set_var("PATH", format!("{}:{path}", home.child("bin").path().display()));
        std::env::set_var("HOME", home.path());
    });
}
