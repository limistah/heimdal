use crate::cli::{ApplyArgs, SyncArgs};
use crate::config::CommandContext;
use crate::git::GitRepo;
use crate::hooks::{run_hooks, HookContext};
use crate::progress::{plural, ApplyProgress};
use crate::utils::{get_verbosity, success, Verbosity};
use anyhow::Result;

pub fn run(args: SyncArgs) -> Result<()> {
    // Acquire lock to prevent concurrent operations
    let _lock = crate::lock::HeimdallLock::acquire()?;

    let mut ctx = CommandContext::load()?;
    let dotfiles_dir = ctx.state.dotfiles_path.clone();

    // pre_sync hooks
    {
        let p = sync_progress();
        let stage = p.stage("Pre-sync hooks");
        run_hooks(
            &ctx.profile.hooks.pre_sync,
            args.dry_run,
            &stage,
            HookContext {
                phase: "pre_sync",
                dotfiles_dir: &dotfiles_dir,
                file: &ctx.file,
                fingerprints: &mut ctx.state.hook_fingerprints,
            },
        )?;
    }

    // pull
    let repo = GitRepo::open(&ctx.state.dotfiles_path);
    {
        let p = sync_progress();
        let stage = p.stage("Dotfiles repo");
        if args.dry_run {
            stage.note("would pull from the remote");
        } else {
            let commits = stage.suspend(|| repo.pull())?;
            if commits > 0 {
                stage.changed("pulled", &plural(commits, "new commit"));
            }
        }
    }

    // Sync history if enabled in config (default: true for both flags)
    let history_enabled = ctx
        .config
        .history
        .as_ref()
        .map(|h| h.enabled)
        .unwrap_or(true);
    let history_sync = ctx.config.history.as_ref().map(|h| h.sync).unwrap_or(true);
    if history_enabled && history_sync {
        crate::commands::history::sync::run_sync(args.dry_run)?;
    }

    // apply — `run_locked`, because this function already holds the lock
    crate::commands::apply::run_locked(ApplyArgs {
        dry_run: args.dry_run,
        prune: args.prune,
        no_prune: args.no_prune,
        ..Default::default()
    })?;

    // post_sync hooks
    {
        let p = sync_progress();
        let stage = p.stage("Post-sync hooks");
        run_hooks(
            &ctx.profile.hooks.post_sync,
            args.dry_run,
            &stage,
            HookContext {
                phase: "post_sync",
                dotfiles_dir: &dotfiles_dir,
                file: &ctx.file,
                fingerprints: &mut ctx.state.hook_fingerprints,
            },
        )?;
    }

    if !args.dry_run {
        // Reload: apply just saved its own changes, which `ctx` predates.
        let mut s = crate::state::State::load()?;
        let sync_only =
            |key: &String| key.starts_with("pre_sync:") || key.starts_with("post_sync:");
        s.hook_fingerprints.extend(
            ctx.state
                .hook_fingerprints
                .into_iter()
                .filter(|(key, _)| sync_only(key)),
        );
        s.last_sync = Some(chrono::Utc::now());
        s.save()?;
    }

    success("Sync complete");
    Ok(())
}

fn sync_progress() -> ApplyProgress {
    if get_verbosity() == Verbosity::Quiet {
        ApplyProgress::noop()
    } else {
        ApplyProgress::new()
    }
}
