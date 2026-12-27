use anyhow::Result;
use colored::Colorize;

use crate::cli::ApplyArgs;
use crate::config::{CommandContext, PruneMode};
use crate::hooks::{run_hooks, HookContext};
use crate::packages::install_for_profile;
use crate::progress::{package_problems, tilde, ApplyProgress, Problem};
use crate::symlink::{
    apply_mappings, apply_stow_walk, compile_ignore_patterns, ApplyContext, LinkResult,
};
use crate::templates::{render_file, RenderOptions, Rendered, NOT_OURS};
use crate::toolchains::install_toolchains_for_profile;
use crate::utils::{get_verbosity, home_dir, verbose, Verbosity};

pub fn run(args: ApplyArgs) -> Result<()> {
    let _lock = crate::lock::HeimdallLock::acquire()?;
    run_locked(args)
}

/// `run` for callers that already hold the process lock, such as `sync`.
pub(crate) fn run_locked(args: ApplyArgs) -> Result<()> {
    let mut ctx = CommandContext::load()?;

    let mut progress = if get_verbosity() == Verbosity::Quiet {
        ApplyProgress::noop()
    } else {
        ApplyProgress::new()
    };

    for key in ctx.file.unknown_keys(&ctx.config) {
        progress.problem(Problem::warning(
            format!("Unknown key '{key}' in {}", ctx.file.name()),
            vec!["heimdal ignores it. Is it a typo?".to_string()],
        ));
    }

    if args.dry_run {
        crate::utils::info("Preview: nothing will be changed");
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

    // ── Pre-apply hooks ──────────────────────────────────────────────────────
    if !args.packages_only {
        let stage = progress.stage("Pre-apply hooks");
        run_hooks(
            &ctx.profile.hooks.pre_apply,
            args.dry_run,
            &stage,
            HookContext {
                phase: "pre_apply",
                dotfiles_dir: &apply_ctx.dotfiles_dir,
                file: &ctx.file,
                fingerprints: &mut ctx.state.hook_fingerprints,
            },
        )?;
    }

    // ── Packages ─────────────────────────────────────────────────────────────
    if !args.dotfiles_only {
        let stage = progress.stage("Packages");
        stage.set_message("checking what's installed");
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
            &ctx.file,
            &ctx.config,
            mode,
            args.dry_run,
            &stage,
            &mut ctx.state,
        );
        if !args.dry_run {
            ctx.state.save()?;
        }
        outcome.extend(install_for_profile(
            &ctx.profile,
            args.dry_run,
            &stage,
            ctx.config.parallel_jobs,
            args.force,
            &mut ctx.state,
        )?);
        // Language-toolchain installs (npm/cargo/go/gem/pip) are a separate
        // axis from OS-level packages — see `crate::toolchains` — but belong
        // to the same section and report.
        outcome.extend(install_toolchains_for_profile(
            &ctx.profile,
            args.dry_run,
            &stage,
            ctx.config.parallel_jobs,
            args.force,
            &mut ctx.state,
        )?);
        progress.unchanged(outcome.skipped.len(), "package");

        let mut log = None;
        if !args.dry_run {
            let mut report =
                crate::report::InstallReport::from_outcome(&outcome, chrono::Utc::now());
            match crate::report::logs_dir()
                .and_then(|dir| crate::report::write_log_in(&dir, &report, &outcome))
            {
                Ok(path) => report.log_path = Some(path),
                Err(e) => crate::utils::warning(&format!("Could not write install log: {}", e)),
            }
            log = report.log_path.as_deref().map(tilde);
            ctx.state.last_install_report = Some(report);
            // Save now so the report (and inventory) survive a later stage
            // bailing out.
            ctx.state.save()?;
        }
        for problem in package_problems(&outcome.failed, log.as_deref()) {
            progress.problem(problem);
        }
    }

    // ── Dotfiles: links, then templates ──────────────────────────────────────
    let mut unlinked = false;
    if !args.packages_only {
        let stage = progress.stage("Dotfiles");
        let mut on_result = |result: &LinkResult| match result {
            LinkResult::Created { dest, .. } => stage.added(&tilde(dest), ""),
            LinkResult::Backed { dest, backup } => stage.changed(
                &tilde(dest),
                &format!("linked, original saved as {}", tilde(backup)),
            ),
            LinkResult::Conflict { dest, .. } => {
                stage.println(format!("{} {}", "✗".red(), tilde(dest)))
            }
            LinkResult::AlreadyLinked { dest } => {
                verbose(&format!("{} is already linked", tilde(dest)))
            }
            LinkResult::Skipped { dest, reason } => {
                verbose(&format!("skipped {}: {reason}", tilde(dest)))
            }
        };
        let results = if ctx.profile.dotfiles.is_empty() {
            apply_stow_walk(&apply_ctx, &mut on_result)?
        } else {
            apply_mappings(
                &apply_ctx,
                &ctx.profile.dotfiles,
                &ctx.state.active_profile,
                &mut on_result,
            )?
        };
        let linked = results
            .iter()
            .filter(|r| matches!(r, LinkResult::AlreadyLinked { .. }))
            .count();
        progress.unchanged(linked, "dotfile");
        for problem in link_problems(&results) {
            unlinked |= problem.fatal;
            progress.problem(problem);
        }

        let mut unchanged_templates = 0;
        for tmpl in &ctx.profile.templates {
            let src = ctx.state.dotfiles_path.join(&tmpl.src);
            let dest = crate::utils::expand_path(&tmpl.dest);
            let opts = RenderOptions {
                dry_run: args.dry_run,
                force: args.force,
                backup: args.backup,
                home_dir: &apply_ctx.home_dir,
            };
            let rendered = &mut ctx.state.rendered_templates;
            let name = tilde(&dest);
            match render_file(&src, &dest, &tmpl.vars, opts, rendered) {
                Ok(Rendered::Created) => stage.added(&name, "from template"),
                Ok(Rendered::Updated) => stage.changed(&name, "updated from template"),
                Ok(Rendered::Unchanged) => unchanged_templates += 1,
                Ok(Rendered::NotCompared) => {
                    stage.note(format!("{name} has secrets, so it isn't compared here"))
                }
                Err(e) => {
                    stage.println(format!("{} {name}", "✗".red()));
                    let reason = e.to_string();
                    progress.problem(if reason == NOT_OURS {
                        Problem::error(format!("{name} {reason}"), replace_hints())
                    } else {
                        Problem::error(format!("{name} (from {})", tmpl.src), vec![reason])
                    });
                }
            }
        }
        progress.unchanged(unchanged_templates, "template");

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

    // ── Post-apply hooks ─────────────────────────────────────────────────────
    let hooks = &ctx.profile.hooks.post_apply;
    if !args.packages_only && !hooks.is_empty() {
        let stage = progress.stage("Post-apply hooks");
        if unlinked {
            // They may rely on a dotfile that isn't there.
            stage.note("not run, because some dotfiles couldn't be linked");
        } else {
            run_hooks(
                hooks,
                args.dry_run,
                &stage,
                HookContext {
                    phase: "post_apply",
                    dotfiles_dir: &apply_ctx.dotfiles_dir,
                    file: &ctx.file,
                    fingerprints: &mut ctx.state.hook_fingerprints,
                },
            )?;
        }
    }

    if !args.dry_run {
        let mut s = ctx.state;
        s.last_apply = Some(chrono::Utc::now());
        s.save()?;
    }

    // Everything that could be done was, and is saved. This still fails if
    // there were errors, so scripts and auto-sync can tell.
    progress.finish(args.dry_run)
}

fn replace_hints() -> Vec<String> {
    vec![
        "Keep a copy and replace it:  heimdal apply --backup".to_string(),
        "Replace it:                  heimdal apply --force".to_string(),
    ]
}

/// Dotfiles that couldn't be linked. Those with the same remedy are one problem.
fn link_problems(results: &[LinkResult]) -> Vec<Problem> {
    let mut problems = Vec::new();
    let mut existing = Vec::new();
    for r in results {
        match r {
            LinkResult::Conflict {
                dest,
                replaceable: true,
                ..
            } => existing.push(tilde(dest)),
            LinkResult::Conflict { dest, reason, .. } => {
                problems.push(Problem::error(tilde(dest), vec![reason.clone()]))
            }
            // A missing or unsafe source, as opposed to one that is filtered out.
            LinkResult::Skipped { dest, reason } if reason.starts_with("source") => {
                problems.push(Problem::warning(tilde(dest), vec![reason.clone()]))
            }
            _ => {}
        }
    }
    match existing.as_slice() {
        [] => {}
        [one] => problems.push(Problem::error(
            format!("{one} already exists and isn't linked to your dotfiles"),
            replace_hints(),
        )),
        many => {
            let mut details = vec![many.join(", ")];
            details.extend(replace_hints());
            problems.push(Problem::error(
                format!(
                    "{} files already exist and aren't linked to your dotfiles",
                    many.len()
                ),
                details,
            ));
        }
    }
    problems
}
