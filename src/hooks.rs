use std::io::{BufRead, BufReader};
use std::process::Stdio;
use std::sync::mpsc;

use anyhow::Result;

use crate::config::HookEntry;
use crate::progress::StageBar;

pub fn run_hooks(hooks: &[HookEntry], dry_run: bool, stage: &StageBar) -> Result<()> {
    for hook in hooks {
        let (cmd, fail_on_error, os_filter): (&str, bool, &[String]) = match hook {
            HookEntry::Simple(s) => (s.as_str(), true, &[]),
            HookEntry::Full {
                command,
                fail_on_error,
                os,
                ..
            } => (command.as_str(), *fail_on_error, os.as_slice()),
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

        let mut viewport = stage.hook_viewport(cmd);

        let mut child = std::process::Command::new("sh")
            .args(["-c", cmd])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;

        let (tx, rx) = mpsc::channel::<String>();

        let tx_out = tx.clone();
        let stdout = child.stdout.take().expect("stdout is piped");
        let stdout_thread = std::thread::spawn(move || {
            for l in BufReader::new(stdout).lines().map_while(Result::ok) {
                let _ = tx_out.send(l);
            }
        });

        let tx_err = tx;
        let stderr = child.stderr.take().expect("stderr is piped");
        let stderr_thread = std::thread::spawn(move || {
            for l in BufReader::new(stderr).lines().map_while(Result::ok) {
                let _ = tx_err.send(l);
            }
        });

        // Drain lines until both reader threads close their senders
        for line in rx {
            viewport.push_line(line);
        }

        stdout_thread.join().ok();
        stderr_thread.join().ok();

        let status = child.wait()?;

        if !status.success() {
            let code = status.code().unwrap_or(-1);
            viewport.failed(code);
            if fail_on_error {
                return Err(crate::error::HeimdallError::HookFailed {
                    command: cmd.to_string(),
                    code,
                }
                .into());
            } else {
                stage.note("failure ignored (fail_on_error: false)");
            }
        } else {
            viewport.succeeded();
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::progress::ApplyProgress;

    fn run(hooks: &[HookEntry], dry_run: bool) -> Result<()> {
        run_hooks(hooks, dry_run, &ApplyProgress::noop().stage("test"))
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
}
