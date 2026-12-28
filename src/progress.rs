//! Terminal output for `heimdal apply`.
//!
//! Output is a log that reads top to bottom: a heading per section, then one
//! line per thing that happened, each printed once, in order, where it belongs.
//! On a terminal a single live line at the bottom shows what is running now;
//! it is erased before anything is printed. Without one (a pipe, a log file)
//! the output is the same minus the live line.
//!
//! `utils::info` and friends print through [`emit`], so messages from anywhere
//! in the program land in the current section instead of on top of the live line.

use colored::Colorize;
use indicatif::{ProgressBar, ProgressStyle};
use std::cell::Cell;
use std::collections::VecDeque;
use std::io::IsTerminal;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The running display, if any.
struct Active {
    /// The live line; hidden when stderr isn't a terminal.
    live: ProgressBar,
    /// Heading to print before the section's first line, so sections with
    /// nothing to say don't appear at all.
    pending_heading: Option<String>,
    in_section: bool,
}

static ACTIVE: Mutex<Option<Active>> = Mutex::new(None);

/// Whether anything was printed yet: headings after that get a blank line.
/// Outlives a display, because `sync` shows several in a row.
static PRINTED: AtomicBool = AtomicBool::new(false);

thread_local! {
    /// Set while the live line is already hidden, where hiding it again would
    /// deadlock.
    static SUSPENDED: Cell<bool> = const { Cell::new(false) };
}

/// Print `line` in the current section, or as it is when no display is running.
pub(crate) fn emit(line: &str, to_stderr: bool) {
    let (live, heading, gap, indent) = match ACTIVE.lock().unwrap().as_mut() {
        Some(a) => (
            Some(a.live.clone()),
            a.pending_heading.take(),
            PRINTED.swap(true, Ordering::Relaxed),
            if a.in_section { "  " } else { "" },
        ),
        None => (None, None, false, ""),
    };
    let print = || {
        if let Some(h) = &heading {
            if gap {
                println!();
            }
            println!("{}", h.bold());
        }
        for l in line.lines() {
            if to_stderr {
                eprintln!("{indent}{l}");
            } else {
                println!("{indent}{l}");
            }
        }
    };
    match live {
        Some(live) if !SUSPENDED.get() => live.suspend(print),
        _ => print(),
    }
}

/// Hide the live line and give `f` the terminal, e.g. for a prompt.
fn suspended<R>(live: &ProgressBar, f: impl FnOnce() -> R) -> R {
    if SUSPENDED.get() {
        return f();
    }
    live.suspend(|| {
        SUSPENDED.set(true);
        let result = f();
        SUSPENDED.set(false);
        result
    })
}

/// A package install that failed.
#[derive(Debug, Clone, Default)]
pub struct FailedPackage {
    pub name: String,
    /// Short error message (stderr, falling back to stdout).
    pub reason: String,
    /// `PackageManager::field_name()` the install ran through (e.g.
    /// "homebrew", "apt", "npm"). Empty when unknown.
    pub manager: String,
    /// Full captured stdout + stderr of the install command, for the
    /// install log. Empty when the command never ran.
    pub output: String,
}

/// Max lines of a failure reason echoed to the terminal; the install log
/// and `heimdal packages report` always have the full text.
const FAILURE_REASON_MAX_LINES: usize = 4;

/// The part of a command's output that says what went wrong. Homebrew puts
/// progress and unrelated warnings before the error and repeats some errors.
/// Output without a recognizable error is kept, except for progress.
fn relevant(output: &str) -> Vec<String> {
    let is_error = |line: &str| {
        let l = line.trim_start().to_lowercase();
        ["error", "e:", "fatal", "failed", "npm err"]
            .iter()
            .any(|e| l.starts_with(e))
            // Homebrew's way to say that a package doesn't exist.
            || l.starts_with("warning: no available")
            || (l.starts_with("warning: cask") && l.contains("is unavailable"))
    };
    let all: Vec<&str> = output.lines().filter(|l| !l.trim().is_empty()).collect();
    let mut lines = all.clone();
    lines.retain(|l| {
        !["==>", "✔", "✘"]
            .iter()
            .any(|p| l.trim_start().starts_with(p))
    });
    if lines.is_empty() {
        lines = all;
    }

    if let Some(mut start) = lines.iter().position(|l| is_error(l)) {
        // Homebrew says which requirement in the lines right before this error.
        if lines[start].contains("nsatisfied requirement") {
            let is_reason = |l: &str| !l.starts_with([' ', '\t']) && !l.starts_with("Warning:");
            while start > 0 && is_reason(lines[start - 1]) {
                start -= 1;
            }
        }
        lines.drain(..start);
    }
    let mut lines: Vec<String> = lines
        .iter()
        .map(|l| l.split_whitespace().collect::<Vec<_>>().join(" "))
        .collect();
    lines.dedup();
    lines
}

/// Group failures that share the exact same error message, preserving the
/// order each message first appeared in. Returns `(reason, labels)`.
fn group_failures(failures: &[FailedPackage]) -> Vec<(Vec<String>, Vec<String>)> {
    let mut groups: Vec<(Vec<String>, Vec<String>)> = Vec::new();
    for f in failures {
        let label = if f.manager.is_empty() {
            f.name.clone()
        } else {
            format!("{} ({})", f.name, f.manager)
        };
        let reason = relevant(&f.reason);
        match groups.iter_mut().find(|(r, _)| *r == reason) {
            Some((_, labels)) => labels.push(label),
            None => groups.push((reason, vec![label])),
        }
    }
    groups
}

/// Something the user should look at. Listed together at the end of the run.
#[derive(Debug, PartialEq, Eq)]
pub struct Problem {
    /// Makes the run fail, as opposed to a warning.
    pub fatal: bool,
    pub title: String,
    /// Explanation and next steps.
    pub details: Vec<String>,
}

impl Problem {
    pub fn error(title: impl Into<String>, details: Vec<String>) -> Self {
        Self {
            fatal: true,
            title: title.into(),
            details,
        }
    }

    pub fn warning(title: impl Into<String>, details: Vec<String>) -> Self {
        Self {
            fatal: false,
            title: title.into(),
            details,
        }
    }

    fn lines(&self, width: usize) -> Vec<String> {
        let mark = if self.fatal {
            "✗".red()
        } else {
            "!".yellow()
        };
        let mut out = vec![format!("  {mark} {}", self.title)];
        for l in &self.details {
            // Commands keep their alignment; prose wraps.
            if l.contains("  ") || console::measure_text_width(l) + 4 <= width {
                out.push(format!("    {l}"));
            } else {
                out.extend(wrap(l.split_whitespace(), "    ", width));
            }
        }
        out
    }
}

/// Failed installs as problems. A reason shared by several packages becomes
/// one problem listing them all — so one root cause (e.g. "Homebrew can't run
/// as root") doesn't repeat 70 times.
pub fn package_problems(failures: &[FailedPackage], log: Option<&str>) -> Vec<Problem> {
    group_failures(failures)
        .into_iter()
        .map(|(reason, labels)| {
            let mut details = Vec::new();
            let title = match labels.as_slice() {
                [label] => label.clone(),
                _ => {
                    // Say a shared manager once: "2 apt packages", then names.
                    let manager = labels[0].rsplit_once(" (").map(|(_, m)| format!(" ({m}"));
                    let names: Option<Vec<&str>> = manager
                        .as_deref()
                        .and_then(|m| labels.iter().map(|l| l.strip_suffix(m)).collect());
                    let kind = match (&names, &manager) {
                        (Some(names), Some(m)) => {
                            details.push(names.join(", "));
                            format!("{} ", m.trim_matches([' ', '(', ')']).replace('_', " "))
                        }
                        _ => {
                            details.push(labels.join(", "));
                            String::new()
                        }
                    };
                    format!("{} {kind}packages failed for the same reason", labels.len())
                }
            };
            details.extend(reason.iter().take(FAILURE_REASON_MAX_LINES).cloned());
            if reason.len() > FAILURE_REASON_MAX_LINES {
                let more = reason.len() - FAILURE_REASON_MAX_LINES;
                details.push(format!("… {more} more line(s) in the log"));
            }
            if let Some(log) = log {
                details.push(format!("Full log: {log}"));
            }
            Problem::error(title, details)
        })
        .collect()
}

/// `path` with the home directory shortened to `~`.
pub fn tilde(path: &Path) -> String {
    match dirs::home_dir().and_then(|h| path.strip_prefix(h).ok().map(Path::to_owned)) {
        Some(rel) => format!("~/{}", rel.display()),
        None => path.display().to_string(),
    }
}

pub fn plural(n: usize, one: &str) -> String {
    format!("{n} {one}{}", if n == 1 { "" } else { "s" })
}

/// Join `words` with spaces into lines of at most `width` columns, each
/// starting with `indent`. A word is never split.
fn wrap<'a>(words: impl Iterator<Item = &'a str>, indent: &str, width: usize) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut used = usize::MAX;
    for word in words {
        let len = console::measure_text_width(word);
        if used.saturating_add(1 + len) > width {
            out.push(format!("{indent}{word}"));
            used = indent.len() + len;
        } else if let Some(line) = out.last_mut() {
            line.push(' ');
            line.push_str(word);
            used += 1 + len;
        }
    }
    out
}

/// Columns available inside a section.
fn section_width() -> usize {
    let (_, cols) = console::Term::stdout().size();
    (if cols > 0 { cols as usize } else { 80 }).saturating_sub(2)
}

/// `text` as one plain line of at most `width` columns.
fn one_line(text: &str, width: usize) -> String {
    let plain = console::strip_ansi_codes(text.lines().next().unwrap_or("")).replace('\t', " ");
    console::truncate_str(&plain, width, "…").into_owned()
}

fn human(d: Duration) -> String {
    match d.as_secs() {
        0 => format!("{:.1}s", d.as_secs_f64()),
        s @ 1..=59 => format!("{s}s"),
        s => format!("{}m {}s", s / 60, s % 60),
    }
}

/// How long something took, or nothing if it was too quick to matter.
fn took(elapsed: Duration) -> String {
    if elapsed < Duration::from_secs(1) {
        return String::new();
    }
    human(elapsed)
}

/// The display for one `apply` run. Dropping it erases the live line.
pub struct ApplyProgress {
    live: Option<ProgressBar>,
    started: Instant,
    changes: Arc<AtomicUsize>,
    /// What needed no action, e.g. `(84, "package")`.
    unchanged: Vec<(usize, &'static str)>,
    problems: Vec<Problem>,
}

/// One section of the output, such as "Packages".
pub struct StageBar {
    /// `None` in quiet mode, which prints nothing.
    live: Option<ProgressBar>,
    changes: Arc<AtomicUsize>,
}

impl ApplyProgress {
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        let live = if std::io::stderr().is_terminal() {
            ProgressBar::new_spinner()
        } else {
            ProgressBar::hidden()
        };
        live.set_style(
            ProgressStyle::with_template("  {spinner:.cyan} {msg}")
                .unwrap()
                .tick_chars("⠋⠙⠹⠸⠼⠴⠦⠧⠇⠏ "),
        );
        *ACTIVE.lock().unwrap() = Some(Active {
            live: live.clone(),
            pending_heading: None,
            in_section: false,
        });
        Self::with(Some(live))
    }

    fn with(live: Option<ProgressBar>) -> Self {
        Self {
            live,
            started: Instant::now(),
            changes: Arc::default(),
            unchanged: vec![],
            problems: vec![],
        }
    }

    /// Prints only problems. For quiet mode.
    pub fn noop() -> Self {
        Self::with(None)
    }

    /// Start a section. Its heading appears with its first line.
    pub fn stage(&self, label: &str) -> StageBar {
        if let Some(live) = &self.live {
            if let Some(a) = ACTIVE.lock().unwrap().as_mut() {
                a.pending_heading = Some(label.to_string());
                a.in_section = true;
            }
            live.set_message(one_line(label, section_width() - 2));
            live.enable_steady_tick(Duration::from_millis(80));
        }
        StageBar {
            live: self.live.clone(),
            changes: Arc::clone(&self.changes),
        }
    }

    /// Count `n` things that were already as they should be.
    pub fn unchanged(&mut self, n: usize, what: &'static str) {
        self.unchanged.push((n, what));
    }

    /// Hold on to a problem until the end of the run.
    pub fn problem(&mut self, problem: Problem) {
        self.problems.push(problem);
    }

    /// Print the problems and the summary. Fails, with the summary as the
    /// error, if any problem was fatal.
    pub fn finish(self, dry_run: bool) -> anyhow::Result<()> {
        if let Some(live) = &self.live {
            live.finish_and_clear();
        }
        let gap = match ACTIVE.lock().unwrap().as_mut() {
            Some(a) if self.live.is_some() => {
                a.pending_heading = None;
                a.in_section = false;
                PRINTED.swap(true, Ordering::Relaxed)
            }
            _ => false,
        };
        let blank = |wanted: bool| {
            if wanted && self.live.is_some() {
                println!();
            }
        };

        if !self.problems.is_empty() {
            blank(gap);
            let title = match self.problems.len() {
                1 => "1 thing needs your attention".to_string(),
                n => format!("{n} things need your attention"),
            };
            eprintln!("{}", title.bold());
            for (i, problem) in self.problems.iter().enumerate() {
                if i > 0 {
                    eprintln!();
                }
                for line in problem.lines(section_width()) {
                    eprintln!("{line}");
                }
            }
        }

        let failed = self.problems.iter().any(|p| p.fatal);
        let summary = self.summary(dry_run);
        blank(gap || !self.problems.is_empty());
        if failed {
            anyhow::bail!(summary);
        }
        if self.live.is_some() {
            println!("{} {summary}", "✓".green().bold());
        }
        Ok(())
    }

    fn summary(&self, dry_run: bool) -> String {
        let time = human(self.started.elapsed());
        let changes = self.changes.load(Ordering::Relaxed);
        let unchanged: usize = self.unchanged.iter().map(|(n, _)| n).sum();

        if changes == 0 && self.problems.is_empty() {
            let what: Vec<String> = self
                .unchanged
                .iter()
                .filter(|(n, _)| *n > 0)
                .map(|(n, what)| plural(*n, what))
                .collect();
            let what = match what.is_empty() {
                true => String::new(),
                false => format!(" · {}", what.join(", ")),
            };
            return format!("Everything is up to date{what} ({time})");
        }

        let mut parts = vec![match changes {
            0 => "no changes".to_string(),
            n => plural(n, "change"),
        }];
        if !self.problems.is_empty() {
            let fatal = self.problems.iter().any(|p| p.fatal);
            let what = if fatal { "problem" } else { "warning" };
            parts.push(plural(self.problems.len(), what));
        }
        if unchanged > 0 {
            parts.push(format!("{unchanged} already up to date"));
        }
        let head = if dry_run {
            "Preview".to_string()
        } else if self.problems.iter().any(|p| p.fatal) {
            format!("Finished in {time}")
        } else {
            format!("Done in {time}")
        };
        format!("{head} · {}", parts.join(", "))
    }
}

impl Drop for ApplyProgress {
    fn drop(&mut self) {
        if let Some(live) = &self.live {
            live.finish_and_clear();
            *ACTIVE.lock().unwrap() = None;
        }
    }
}

impl StageBar {
    /// Print a line in this section.
    pub fn println(&self, msg: impl AsRef<str>) {
        if self.live.is_some() {
            emit(msg.as_ref(), false);
        }
    }

    fn change(&self, mark: colored::ColoredString, name: &str, detail: &str) {
        self.changes.fetch_add(1, Ordering::Relaxed);
        if detail.is_empty() {
            self.println(format!("{mark} {name}"));
        } else {
            self.println(format!("{mark} {name:<14}  {}", detail.dimmed()));
        }
    }

    pub fn added(&self, name: &str, detail: &str) {
        self.change("+".green(), name, detail);
    }

    pub fn removed(&self, name: &str, detail: &str) {
        self.change("-".red(), name, detail);
    }

    pub fn changed(&self, name: &str, detail: &str) {
        self.change("~".yellow(), name, detail);
    }

    /// Worth mentioning, but not a change: `· msg`.
    pub fn note(&self, msg: impl AsRef<str>) {
        self.println(format!("· {}", msg.as_ref()).dimmed().to_string());
    }

    /// Hide the live line, run `f` with the terminal to itself (e.g. to show a
    /// password prompt), then bring it back.
    pub fn suspend<F: FnOnce() -> R, R>(&self, f: F) -> R {
        match &self.live {
            Some(live) => suspended(live, f),
            None => f(),
        }
    }

    /// Say what is happening now, on the live line.
    pub fn set_message(&self, msg: impl AsRef<str>) {
        if let Some(live) = &self.live {
            live.set_message(one_line(msg.as_ref(), section_width() - 2));
        }
    }

    /// Show the heading now, so the live line appears under it.
    fn open(&self) {
        self.println("");
    }

    pub fn package_bar(&self, total: usize) -> PackageBar {
        self.open();
        PackageBar {
            stage: StageBar {
                live: self.live.clone(),
                changes: Arc::clone(&self.changes),
            },
            total,
            state: Mutex::default(),
        }
    }

    #[must_use]
    pub fn hook_viewport(&self, command: &str) -> HookViewport<'_> {
        self.open();
        self.set_message(command);
        HookViewport {
            stage: self,
            command: one_line(command, section_width() - 12),
            started: Instant::now(),
            tail: VecDeque::new(),
        }
    }
}

#[derive(Default)]
struct PackageBarState {
    active: Vec<(String, Instant)>,
    finished: usize,
    failed: usize,
}

/// Reports parallel installs: a line for each one that finishes, and those
/// still running on the live line. Why something failed is explained at the
/// end of the run; see [`package_problems`].
pub struct PackageBar {
    stage: StageBar,
    total: usize,
    state: Mutex<PackageBarState>,
}

impl PackageBar {
    pub fn record_start(&self, pkg: &str) {
        let mut s = self.state.lock().unwrap();
        s.active.push((pkg.to_string(), Instant::now()));
        self.stage.set_message(Self::status(&s, self.total));
    }

    pub fn record_success(&self, pkg: &str) {
        let elapsed = self.finish(pkg, false);
        self.stage.added(pkg, &took(elapsed));
    }

    /// The install had nothing to do: the package is there as `installed_as`.
    pub fn record_unchanged(&self, pkg: &str, installed_as: &str) {
        self.finish(pkg, false);
        self.stage
            .note(format!("{pkg} is already installed as {installed_as}"));
    }

    pub fn record_failure(&self, pkg: &str) {
        self.finish(pkg, true);
        self.stage.println(format!("{} {pkg}", "✗".red()));
    }

    fn finish(&self, pkg: &str, failed: bool) -> Duration {
        let mut s = self.state.lock().unwrap();
        let started = match s.active.iter().position(|(p, _)| p == pkg) {
            Some(i) => s.active.remove(i).1,
            None => Instant::now(),
        };
        s.finished += 1;
        s.failed += usize::from(failed);
        self.stage.set_message(Self::status(&s, self.total));
        started.elapsed()
    }

    /// e.g. "3 of 8 (1 failed) · installing vim, tmux". Comes before the names, so
    /// clipping a long list never hides the count.
    fn status(s: &PackageBarState, total: usize) -> String {
        let failed = match s.failed {
            0 => String::new(),
            n => format!(" ({n} failed)"),
        };
        let names: Vec<&str> = s.active.iter().map(|(p, _)| p.as_str()).collect();
        format!(
            "{} of {total}{failed} · installing {}",
            s.finished,
            names.join(", ")
        )
    }
}

/// Follows a hook's output: the latest line shows on the live line, and the
/// last few are printed if the hook fails.
pub struct HookViewport<'a> {
    stage: &'a StageBar,
    command: String,
    started: Instant,
    tail: VecDeque<String>,
}

impl HookViewport<'_> {
    const MAX_LINES: usize = 10;

    pub fn push_line(&mut self, line: String) {
        if !line.trim().is_empty() {
            self.stage
                .set_message(format!("{} › {}", self.command, line.trim()));
        }
        if self.tail.len() == Self::MAX_LINES {
            self.tail.pop_front();
        }
        self.tail.push_back(line);
    }

    pub fn succeeded(self) {
        let elapsed = took(self.started.elapsed());
        self.stage.println(format!(
            "{} {}  {}",
            "✓".green(),
            self.command,
            elapsed.dimmed()
        ));
    }

    pub fn failed(self, code: i32) {
        self.stage
            .println(format!("{} {} (exit {code})", "✗".red(), self.command));
        for line in &self.tail {
            self.stage.println(format!("    {}", line.dimmed()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn failed(name: &str, manager: &str, reason: &str) -> FailedPackage {
        FailedPackage {
            name: name.into(),
            manager: manager.into(),
            reason: reason.into(),
            ..Default::default()
        }
    }

    #[test]
    fn single_failure_is_named_with_its_reason_and_log() {
        let got = package_problems(
            &[failed("curl", "apt", "E: no such package\n\n  hint")],
            Some("~/log"),
        );
        assert_eq!(
            got,
            [Problem::error(
                "curl (apt)",
                vec![
                    "E: no such package".into(),
                    "hint".into(),
                    "Full log: ~/log".into()
                ]
            )]
        );
    }

    #[test]
    fn shared_reason_is_one_problem_that_fits_the_width() {
        let fails: Vec<_> = (0..70)
            .map(|i| failed(&format!("pkg{i}"), "homebrew", "can't run as root"))
            .collect();
        let got = package_problems(&fails, None);
        assert_eq!(got.len(), 1);
        assert_eq!(
            got[0].title,
            "70 homebrew packages failed for the same reason"
        );
        let lines = got[0].lines(60);
        assert!(lines.iter().any(|l| l.ends_with("pkg69")));
        assert!(lines.iter().all(|l| console::measure_text_width(l) <= 60));
    }

    /// Outputs of Homebrew 7, apt, apk and cargo.
    #[test]
    fn reason_starts_at_the_error() {
        let noise = "==> Downloading Homebrew API data\n\
                     ✔︎ JSON API packages.arm64_golden_gate.jws.json\n";
        for (output, want) in [
            (
                "Warning: The following taps are not trusted:\n  a/b\n\nTrust it with:\n  \
                 brew trust a/b\nError: x: disabled!\nError: x: disabled!",
                vec!["Error: x: disabled!"],
            ),
            (
                "Warning: No available formula with the name \"x\". Did you mean y?",
                vec!["Warning: No available formula with the name \"x\". Did you mean y?"],
            ),
            (
                "Warning: Cask 'x' is unavailable: No Cask with this name exists.",
                vec!["Warning: Cask 'x' is unavailable: No Cask with this name exists."],
            ),
            (
                "Warning: The following taps are not trusted:\n  a/b\nFor more information, see:\n  \
                 https://docs.brew.sh/Tap-Trust\nmas: This formula requires macOS.\n\
                 Error: An unsatisfied requirement failed this build.",
                vec![
                    "mas: This formula requires macOS.",
                    "Error: An unsatisfied requirement failed this build.",
                ],
            ),
            (
                "✘ Bottle x (1.0)\nError: x: Failed to download\n✘ Bottle y (1.0)\n\
                 Error: y: Failed to download",
                vec!["Error: x: Failed to download", "Error: y: Failed to download"],
            ),
            ("something else", vec!["something else"]),
            (
                "Reading package lists...\nE: Unable to locate package x",
                vec!["E: Unable to locate package x"],
            ),
            (
                "ERROR: unable to select packages:\n  x (no such package):\n    required by: world[x]",
                vec![
                    "ERROR: unable to select packages:",
                    "x (no such package):",
                    "required by: world[x]",
                ],
            ),
            (
                "    Updating crates.io index\nerror: could not find `x` in registry",
                vec!["error: could not find `x` in registry"],
            ),
        ] {
            assert_eq!(relevant(&format!("{noise}{output}")), want);
        }
        assert_eq!(relevant(noise).len(), 2, "never hide everything");
    }

    #[test]
    fn long_reason_is_cut_with_a_pointer_to_the_log() {
        let reason = (0..9).map(|i| format!("line {i}\n")).collect::<String>();
        let details = &package_problems(&[failed("x", "", &reason)], None)[0].details;
        assert_eq!(details.len(), FAILURE_REASON_MAX_LINES + 1);
        assert_eq!(details.last().unwrap(), "… 5 more line(s) in the log");
    }

    #[test]
    fn summary_wording() {
        let mut p = ApplyProgress::noop();
        p.unchanged(84, "package");
        p.unchanged(1, "dotfile");
        p.unchanged(0, "template");
        let idle = p.summary(false);
        assert!(
            idle.starts_with("Everything is up to date · 84 packages, 1 dotfile ("),
            "{idle}"
        );

        let stage = p.stage("Packages");
        stage.added("jq", "");
        assert!(p
            .summary(false)
            .ends_with("· 1 change, 85 already up to date"));
        assert!(p.summary(true).starts_with("Preview · 1 change"));

        p.problem(Problem::warning("w", vec![]));
        assert!(p.summary(false).contains("1 change, 1 warning"));
        p.problem(Problem::error("e", vec![]));
        assert!(p.summary(false).starts_with("Finished in "));
        assert!(p.summary(false).contains("2 problems"));
    }

    #[test]
    fn status_leads_with_the_count() {
        let s = PackageBarState {
            active: vec![
                ("vim".into(), Instant::now()),
                ("jq".into(), Instant::now()),
            ],
            finished: 3,
            failed: 1,
        };
        assert_eq!(
            PackageBar::status(&s, 8),
            "3 of 8 (1 failed) · installing vim, jq"
        );
    }

    #[test]
    fn one_line_is_plain_single_and_clipped() {
        assert_eq!(one_line("\u{1b}[31mred\u{1b}[0m\nmore", 80), "red");
        assert_eq!(one_line("abcdefgh", 5), "abcd…");
    }

    #[test]
    fn messages_inside_suspend_do_not_deadlock() {
        let progress = ApplyProgress::new();
        let stage = progress.stage("Packages");
        let value = stage.suspend(|| {
            crate::utils::info("inside");
            stage.suspend(|| 42)
        });
        assert_eq!(value, 42);
    }
}
