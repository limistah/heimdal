//! Shows what `heimdal apply` looks like, without changing anything.
//!
//! Run with: `cargo run --example apply_progress_demo`

use heimdal::progress::{package_problems, ApplyProgress, FailedPackage, Problem};
use std::{thread::sleep, time::Duration};

fn main() {
    let mut progress = ApplyProgress::new();

    let stage = progress.stage("Packages");
    stage.removed("yazi", "no longer in heimdal.yaml");
    let bar = stage.package_bar(4);
    for pkg in ["jq", "tmux", "vim", "docker-desktop"] {
        bar.record_start(pkg);
    }
    for (pkg, millis) in [("jq", 700), ("tmux", 900)] {
        sleep(Duration::from_millis(millis));
        bar.record_success(pkg);
    }
    sleep(Duration::from_millis(600));
    bar.record_failure("docker-desktop");
    sleep(Duration::from_millis(900));
    bar.record_success("vim");
    progress.unchanged(84, "package");
    let failed = FailedPackage {
        name: "docker-desktop".into(),
        manager: "homebrew_casks".into(),
        reason: "It seems there is already an App at '/Applications/Docker.app'".into(),
        ..Default::default()
    };
    for problem in package_problems(&[failed], Some("~/.heimdal/logs/install.log")) {
        progress.problem(problem);
    }

    let stage = progress.stage("Dotfiles");
    stage.added("~/.config/rex", "");
    stage.changed("~/.gitconfig", "updated from template");
    progress.unchanged(56, "dotfile");
    progress.problem(Problem::warning(
        "Unknown key 'oops' in heimdal.yaml",
        vec!["heimdal ignores it. Is it a typo?".into()],
    ));

    if let Err(summary) = progress.finish(false) {
        eprintln!("✗ {summary}");
    }
}
