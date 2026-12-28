use std::cell::RefCell;
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read};
use std::path::Path;
use std::process::Stdio;
use std::sync::mpsc;

use anyhow::Result;

use crate::config::{ConfigFile, HookEntry};
use crate::progress::StageBar;

/// What the hooks of one phase, such as `post_apply`, have to work with.
pub struct HookContext<'a> {
    pub phase: &'static str,
    pub dotfiles_dir: &'a Path,
    pub file: &'a ConfigFile,
    /// `State::hook_fingerprints`. Updated once all hooks have succeeded.
    pub fingerprints: &'a mut BTreeMap<String, String>,
}

pub fn run_hooks(
    hooks: &[HookEntry],
    dry_run: bool,
    stage: &StageBar,
    ctx: HookContext,
) -> Result<()> {
    let mut asked = BTreeMap::new();
    for hook in hooks {
        let (cmd, fail_on_error, os_filter): (&str, bool, &[String]) = match hook {
            HookEntry::Simple(s) => (s.as_str(), true, &[]),
            HookEntry::Full {
                command,
                fail_on_error,
                os,
                ..
            } => (command.as_str(), *fail_on_error, os.as_slice()),
            HookEntry::Function { at, .. } if dry_run => {
                stage.note(format!("would run the function at {at}"));
                continue;
            }
            HookEntry::Function { lua_hook, at } => {
                asked.extend(call_function(*lua_hook, at, stage, &ctx)?);
                continue;
            }
        };

        let current_os = crate::utils::os_name();
        if !os_filter.is_empty() && !os_filter.iter().any(|o| o == current_os) {
            crate::utils::verbose(&format!(
                "Hook skipped (OS filter [{}] does not match {}): {}",
                os_filter.join(", "),
                current_os,
                cmd,
            ));
            continue;
        }

        if dry_run {
            stage.note(format!("would run {cmd}"));
            continue;
        }

        let done = run_command(cmd, stage)?;
        if done.code != 0 {
            if fail_on_error {
                return Err(crate::error::HeimdallError::HookFailed {
                    command: cmd.to_string(),
                    code: done.code,
                }
                .into());
            }
            stage.note("failure ignored (fail_on_error: false)");
        }
    }
    ctx.fingerprints.extend(asked);
    Ok(())
}

struct Finished {
    /// The exit code, or -1 if a signal ended it.
    code: i32,
    stdout: String,
}

/// Run `cmd` in a shell, showing its progress and result in `stage`.
fn run_command(cmd: &str, stage: &StageBar) -> Result<Finished> {
    let mut viewport = stage.hook_viewport(cmd);

    let mut child = std::process::Command::new("sh")
        .args(["-c", cmd])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;

    // Lines from both streams, in the order they arrive. True for stdout.
    let (tx, rx) = mpsc::channel::<(bool, String)>();
    let follow = |stream: Box<dyn Read + Send>, is_stdout: bool| {
        let tx = tx.clone();
        std::thread::spawn(move || {
            for l in BufReader::new(stream).lines().map_while(Result::ok) {
                let _ = tx.send((is_stdout, l));
            }
        })
    };
    let readers = [
        follow(
            Box::new(child.stdout.take().expect("stdout is piped")),
            true,
        ),
        follow(
            Box::new(child.stderr.take().expect("stderr is piped")),
            false,
        ),
    ];
    drop(tx);

    // Ends once both readers have closed their senders.
    let mut stdout = Vec::new();
    for (is_stdout, line) in rx {
        if is_stdout {
            stdout.push(line.clone());
        }
        viewport.push_line(line);
    }
    for reader in readers {
        reader.join().ok();
    }

    let status = child.wait()?;
    let code = status.code().unwrap_or(-1);
    if status.success() {
        viewport.succeeded();
    } else {
        viewport.failed(code);
    }
    Ok(Finished {
        code,
        stdout: stdout.join("\n"),
    })
}

/// Call a hook function from `heimdal.lua` with its `run` table. Returns the
/// fingerprints of the paths it asked about.
fn call_function(
    index: usize,
    at: &str,
    stage: &StageBar,
    ctx: &HookContext,
) -> Result<BTreeMap<String, String>> {
    let program = ctx.file.program.as_ref();
    let Some((program, function)) =
        program.and_then(|p| p.hooks.get(index).map(|function| (p, function)))
    else {
        anyhow::bail!("Hook {at} is a function, which only heimdal.lua can have");
    };
    let asked = RefCell::new(BTreeMap::new());
    let result = program.lua.scope(|scope| {
        let run = program.lua.create_table()?;
        run.set(
            "sh",
            scope.create_function(|_, cmd: String| {
                let done = run_command(&cmd, stage).map_err(mlua::Error::external)?;
                if done.code != 0 {
                    let why = format!("`{cmd}` failed (exit {})", done.code);
                    return Err(mlua::Error::runtime(why));
                }
                Ok(done.stdout)
            })?,
        )?;
        run.set(
            "changed",
            scope.create_function(|_, path: String| {
                let full = ctx.dotfiles_dir.join(crate::utils::expand_path(&path));
                let now = fingerprint(&full);
                let key = format!("{}:{path}", ctx.phase);
                let changed = ctx.fingerprints.get(&key) != Some(&now);
                asked.borrow_mut().insert(key, now);
                Ok(changed)
            })?,
        )?;
        function.call::<()>(run)
    });
    result.map_err(|e| {
        anyhow::anyhow!(
            "The {} hook at {at} failed: {}",
            ctx.phase,
            crate::lua_config::message(&e)
        )
    })?;
    Ok(asked.into_inner())
}

/// A hash of the file at `path`, or of everything in the folder there.
fn fingerprint(path: &Path) -> String {
    let mut hash = blake3::Hasher::new();
    let entries = walkdir::WalkDir::new(path)
        // The path itself may be a link into the dotfiles repo.
        .follow_root_links(true)
        .sort_by_file_name()
        .into_iter()
        .filter_entry(|e| e.file_name() != ".git");
    for entry in entries {
        let Ok(entry) = entry else {
            // Missing or unreadable: different from any content.
            hash.update(b"unreadable");
            continue;
        };
        let name = entry.path().strip_prefix(path).unwrap_or(entry.path());
        let contents = if entry.file_type().is_symlink() {
            let target = std::fs::read_link(entry.path()).unwrap_or_default();
            target.to_string_lossy().into_owned().into_bytes()
        } else if entry.path().is_file() {
            std::fs::read(entry.path()).unwrap_or_default()
        } else {
            Vec::new()
        };
        // Lengths keep "ab" + "c" apart from "a" + "bc".
        for part in [name.to_string_lossy().as_bytes(), &contents] {
            hash.update(&(part.len() as u64).to_le_bytes());
            hash.update(part);
        }
    }
    hash.finalize().to_hex().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::progress::ApplyProgress;

    fn run(hooks: &[HookEntry], dry_run: bool) -> Result<()> {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("heimdal.yaml");
        std::fs::write(&path, "heimdal: { version: \"1\" }\nprofiles: {}\n").unwrap();
        let (file, _) = crate::config::load_config_file(&path).unwrap();
        let ctx = HookContext {
            phase: "post_apply",
            dotfiles_dir: dir.path(),
            file: &file,
            fingerprints: &mut BTreeMap::new(),
        };
        run_hooks(hooks, dry_run, &ApplyProgress::noop().stage("test"), ctx)
    }

    fn full(command: &str, os: &[&str], fail_on_error: bool) -> HookEntry {
        HookEntry::Full {
            command: command.to_string(),
            description: None,
            os: os.iter().map(|s| s.to_string()).collect(),
            fail_on_error,
        }
    }

    #[test]
    fn dry_run_does_not_execute() {
        run(&[HookEntry::Simple("exit 1".to_string())], true).unwrap();
    }

    #[test]
    fn success_and_failure() {
        run(&[HookEntry::Simple("echo hello".to_string())], false).unwrap();
        assert!(run(&[full("exit 1", &[], true)], false).is_err());
        run(&[full("exit 1", &[], false)], false).unwrap();
    }

    #[test]
    fn skips_other_os() {
        run(&[full("exit 1", &["not-an-os"], true)], false).unwrap();
    }

    #[test]
    fn yaml_cannot_name_a_function() {
        let hook = HookEntry::Function {
            lua_hook: 0,
            at: "x".to_string(),
        };
        assert!(run(&[hook], false).is_err());
    }

    #[test]
    fn fingerprint_follows_contents() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a");
        let missing = fingerprint(&path);
        std::fs::create_dir_all(path.join("b/.git")).unwrap();
        std::fs::write(path.join("b/f"), "1").unwrap();
        let first = fingerprint(&path);
        assert_ne!(first, missing);
        assert_eq!(first, fingerprint(&path));
        std::fs::write(path.join("b/.git/x"), "ignored").unwrap();
        assert_eq!(first, fingerprint(&path));
        std::fs::write(path.join("b/f"), "2").unwrap();
        assert_ne!(first, fingerprint(&path));
        std::fs::write(path.join("b/f"), "1").unwrap();
        assert_eq!(first, fingerprint(&path));
        std::fs::rename(path.join("b/f"), path.join("b/g")).unwrap();
        assert_ne!(first, fingerprint(&path));
    }
}
