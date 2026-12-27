use anyhow::Result;
use colored::Colorize;
use std::time::Instant;

use crate::cli::ApplyArgs;
use crate::config::{CommandContext, PruneMode};
use crate::hooks::run_hooks;
use crate::packages::install_for_profile;
use crate::progress::ApplyProgress;
use crate::symlink::{
    apply_mappings, apply_stow_walk, compile_ignore_patterns, ApplyContext, LinkResult,
};
use crate::toolchains::install_toolchains_for_profile;
use crate::utils::{get_verbosity, home_dir, Verbosity};

pub fn run(args: ApplyArgs) -> Result<()> {
    let _lock = crate::lock::HeimdallLock::acquire()?;
    run_locked(args)
}

/// `run` for callers that already hold the process lock, such as `sync`.
pub(crate) fn run_locked(args: ApplyArgs) -> Result<()> {
    let mut ctx = CommandContext::load()?;

    // Build progress: 5 stages. Use noop in quiet mode.
    let progress = if get_verbosity() == Verbosity::Quiet {
        ApplyProgress::noop()
    } else {
        ApplyProgress::new(5)
    };

    let yaml = std::fs::read_to_string(ctx.state.dotfiles_path.join("heimdal.yaml"))?;
    for key in crate::config::unknown_keys(&yaml, &ctx.config) {
        crate::utils::warning(&format!(
            "Unknown key '{key}' in heimdal.yaml is ignored. Is it a typo?"
        ));
    }

    if args.dry_run {
        crate::utils::info("Dry-run mode — no changes will be made");
    }

    // Dotfiles kept in git submodules (e.g. oh-my-zsh) must be checked out
    // before anything links or sources them. `heimdal sync` runs apply after
    // pulling, so this also picks up submodules added upstream.
    match crate::git::GitRepo::open(&ctx.state.dotfiles_path).ensure_submodules(args.dry_run) {
        Ok(done) if !done.is_empty() && !args.dry_run => crate::utils::info(&format!(
            "Initialized {} git submodule(s): {}",
            done.len(),
            done.join(", ")
        )),
        Ok(_) => {}
        Err(e) => crate::utils::warning(&format!("{}", e)),
    }

    if let crate::privilege::Identity::SudoFrom(ref user) = crate::privilege::current_identity() {
        crate::utils::warning(&format!(
            "heimdal is running under sudo. Homebrew, mas and language toolchains will run as \
             '{user}' (Homebrew refuses root). You don't need sudo — heimdal asks for your \
             password when a package needs it."
        ));
    }

    let ignore_patterns = compile_ignore_patterns(&ctx.profile.ignore);
    let apply_ctx = ApplyContext {
        dotfiles_dir: ctx.state.dotfiles_path.clone(),
        home_dir: home_dir()?,
        dry_run: args.dry_run,
        force: args.force,
        backup: args.backup,
        ignore_patterns,
    };

    // ── [1/5] Pre-apply hooks ────────────────────────────────────────────────
    let t = Instant::now();
    let stage1 = progress.stage(1, "Pre-apply hooks");
    if !args.packages_only {
        let mut vp = stage1.hook_viewport();
        run_hooks(&ctx.profile.hooks.pre_apply, args.dry_run, &stage1, &mut vp)?;
    }
    stage1.finish_success(t.elapsed());

    // ── [2/5] Installing packages ────────────────────────────────────────────
    let t = Instant::now();
    let stage2 = progress.stage(2, "Installing packages");
    let mut failed_packages = 0;
    if !args.dotfiles_only {
        let mode = if args.no_prune {
            PruneMode::Off
        } else if args.prune {
            PruneMode::Auto
        } else {
            ctx.config.prune
        };
        // Before installing, so a package that moved between managers (say
        // formula to cask) doesn't clash with its old copy.
        let mut outcome = crate::prune::run(
            &ctx.config,
            &yaml,
            mode,
            args.dry_run,
            &stage2,
            &mut ctx.state,
        );
        if !args.dry_run {
            ctx.state.save()?;
        }
        outcome.extend(install_for_profile(
            &ctx.profile,
            args.dry_run,
            &stage2,
            ctx.config.parallel_jobs,
            args.force,
            &mut ctx.state,
        )?);
        // Language-toolchain installs (npm/cargo/go/gem/pip) are a separate
        // axis from OS-level packages — see `crate::toolchains` — but share
        // this same stage and its failure reporting.
        outcome.extend(install_toolchains_for_profile(
            &ctx.profile,
            args.dry_run,
            &stage2,
            ctx.config.parallel_jobs,
            args.force,
            &mut ctx.state,
        )?);
        failed_packages = outcome.failed.len();
        if outcome.failed.is_empty() {
            stage2.finish_success(t.elapsed());
        } else {
            stage2.finish_warn(t.elapsed(), &outcome.failed);
        }

        if !args.dry_run {
            let mut report =
                crate::report::InstallReport::from_outcome(&outcome, chrono::Utc::now());
            match crate::report::logs_dir()
                .and_then(|dir| crate::report::write_log_in(&dir, &report, &outcome))
            {
                Ok(path) => report.log_path = Some(path),
                Err(e) => crate::utils::warning(&format!("Could not write install log: {}", e)),
            }
            // Separate short lines: StageBar::println clips to the terminal
            // width, so one long line would cut off the log path.
            stage2.println(format!("      {}", report.summary()));
            if !outcome.failed.is_empty() {
                stage2.println("      Details: heimdal packages report --failed");
                if let Some(ref p) = report.log_path {
                    stage2.println(format!("      Full log: {}", p.display()));
                }
            }
            ctx.state.last_install_report = Some(report);
            // Save now so the report (and inventory) survive a later stage
            // bailing out, e.g. on a symlink conflict.
            ctx.state.save()?;
        }
    } else {
        stage2.finish_success(t.elapsed());
    }

    // ── [3/5] Symlinks ───────────────────────────────────────────────────────
    let t = Instant::now();
    let stage3 = progress.stage(3, "Symlinks");
    if !args.packages_only {
        let mut linked: u64 = 0;
        let mut warnings: usize = 0;

        let results = {
            let mut on_result = |result: &LinkResult| {
                match result {
                    LinkResult::Created { .. }
                    | LinkResult::AlreadyLinked { .. }
                    | LinkResult::Backed { .. } => {
                        linked += 1;
                    }
                    _ => {}
                }
                match result {
                    LinkResult::Conflict { dest, reason } => {
                        stage3.println(format!(
                            "         {} conflict  {} — {}",
                            "!".yellow(),
                            dest.display(),
                            reason
                        ));
                        warnings += 1;
                    }
                    LinkResult::Backed { dest, backup } => {
                        stage3.println(format!(
                            "         {} backed    {} → {}",
                            "!".yellow(),
                            dest.display(),
                            backup.display()
                        ));
                        warnings += 1;
                    }
                    LinkResult::Skipped { dest, reason } => {
                        stage3.println(format!(
                            "         · skipped   {} — {}",
                            dest.display(),
                            reason
                        ));
                    }
                    _ => {}
                }
                stage3.set_message(format!("{} linked", linked));
            };

            if ctx.profile.dotfiles.is_empty() {
                apply_stow_walk(&apply_ctx, &mut on_result)?
            } else {
                apply_mappings(
                    &apply_ctx,
                    &ctx.profile.dotfiles,
                    &ctx.state.active_profile,
                    &mut on_result,
                )?
            }
        };

        let conflicts: Vec<_> = results
            .iter()
            .filter(|r| matches!(r, LinkResult::Conflict { .. }))
            .collect();
        if !conflicts.is_empty() {
            anyhow::bail!(
                "{} conflict(s) found. Use --force to overwrite or --backup to save originals.",
                conflicts.len()
            );
        }

        stage3.finish_with_counts(t.elapsed(), linked, warnings);
    } else {
        stage3.finish_success(t.elapsed());
    }

    // ── [4/5] Templates ──────────────────────────────────────────────────────
    let t = Instant::now();
    let stage4 = progress.stage(4, "Templates");
    let mut failed_templates = 0;
    if !args.packages_only {
        for tmpl in &ctx.profile.templates {
            let src = ctx.state.dotfiles_path.join(&tmpl.src);
            let dest = crate::utils::expand_path(&tmpl.dest);
            let opts = crate::templates::RenderOptions {
                dry_run: args.dry_run,
                force: args.force,
                backup: args.backup,
                home_dir: &apply_ctx.home_dir,
            };
            let rendered = &mut ctx.state.rendered_templates;
            if let Err(e) = crate::templates::render_file(&src, &dest, &tmpl.vars, opts, rendered) {
                crate::utils::warning(&format!("Template '{}' failed: {}", tmpl.src, e));
                failed_templates += 1;
            }
        }
        #[cfg(target_os = "macos")]
        if let Some(ref defaults_config) = ctx.config.defaults {
            if defaults_config.enabled {
                if let Err(e) = crate::defaults::export_all(
                    &ctx.state.dotfiles_path,
                    defaults_config,
                    args.dry_run,
                ) {
                    crate::utils::warning(&format!("Defaults export failed: {}", e));
                }
            }
        }
    }
    stage4.finish_success(t.elapsed());

    // ── [5/5] Post-apply hooks ───────────────────────────────────────────────
    let t = Instant::now();
    let stage5 = progress.stage(5, "Post-apply hooks");
    if !args.packages_only {
        let mut vp = stage5.hook_viewport();
        run_hooks(
            &ctx.profile.hooks.post_apply,
            args.dry_run,
            &stage5,
            &mut vp,
        )?;
    }
    stage5.finish_success(t.elapsed());

    // Persist state timestamp
    if !args.dry_run {
        let mut s = ctx.state;
        s.last_apply = Some(chrono::Utc::now());
        s.save()?;
    }

    // Everything that could be done was, and is saved. Still exit non-zero, so
    // scripts and auto-sync can tell that something needs attention.
    anyhow::ensure!(
        failed_packages == 0 && failed_templates == 0,
        "apply finished with problems: {failed_packages} package(s) and {failed_templates} \
         template(s) failed"
    );
    Ok(())
}
