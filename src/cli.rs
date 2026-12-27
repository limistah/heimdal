use clap::{Args, Parser, Subcommand};

#[derive(Parser)]
#[command(name = "heimdal", version, about = "Universal dotfile manager")]
#[command(propagate_version = true)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Commands,
    #[arg(
        short,
        long,
        global = true,
        help = "Enable verbose output",
        conflicts_with = "quiet"
    )]
    pub verbose: bool,
    #[arg(
        short,
        long,
        global = true,
        help = "Suppress all output",
        conflicts_with = "verbose"
    )]
    pub quiet: bool,
    #[arg(long, global = true, help = "Disable color output")]
    pub no_color: bool,
}

#[derive(Subcommand)]
pub enum Commands {
    /// Initialize heimdal on this machine
    Init(InitArgs),
    /// Apply configuration (create symlinks + install packages)
    Apply(ApplyArgs),
    /// Show current status
    Status(StatusArgs),
    /// Pull from remote and apply
    Sync(SyncArgs),
    /// Show local changes compared to repository
    Diff(DiffArgs),
    /// Commit dotfile changes to git
    Commit(CommitArgs),
    /// Profile management
    Profile {
        #[command(subcommand)]
        action: ProfileCmd,
    },
    /// Package management
    Packages {
        #[command(subcommand)]
        action: PackagesCmd,
    },
    /// Template operations
    Template {
        #[command(subcommand)]
        action: TemplateCmd,
    },
    /// Secret management
    Secret {
        #[command(subcommand)]
        action: SecretCmd,
    },
    /// Import from another dotfile manager
    Import(ImportArgs),
    /// Interactive setup wizard
    Wizard,
    /// Validate heimdal.yaml configuration
    Validate(ValidateArgs),
    /// Rollback to a previous state
    Rollback(RollbackArgs),
    /// Work with the config file
    Config {
        #[command(subcommand)]
        action: ConfigCmd,
    },
    /// State management
    State {
        #[command(subcommand)]
        action: StateCmd,
    },
    /// Background sync management
    AutoSync {
        #[command(subcommand)]
        action: AutoSyncCmd,
    },
    /// Encryption key management (bifrost)
    Key {
        #[command(subcommand)]
        action: KeyCmd,
    },
    /// Shell history management
    History {
        #[command(subcommand)]
        action: HistoryCmd,
    },
    /// macOS defaults (preferences) management
    #[cfg(target_os = "macos")]
    Defaults {
        #[command(subcommand)]
        action: DefaultsCmd,
    },
}

#[derive(Args)]
pub struct InitArgs {
    #[arg(short, long, help = "Git repository URL for your dotfiles")]
    pub repo: String,
    #[arg(short, long, help = "Profile name (e.g. work, personal)")]
    pub profile: String,
    #[arg(long, help = "Local dotfiles path (default: ~/.dotfiles)")]
    pub path: Option<String>,
    #[arg(long, help = "Skip git clone if directory already exists")]
    pub no_clone: bool,
}

#[derive(Args, Default)]
pub struct ApplyArgs {
    #[arg(short = 'n', long, help = "Preview without making changes")]
    pub dry_run: bool,
    #[arg(
        short,
        long,
        help = "Overwrite existing files and force-reinstall packages"
    )]
    pub force: bool,
    #[arg(long, help = "Backup existing files instead of failing")]
    pub backup: bool,
    #[arg(long, help = "Only create symlinks, skip packages")]
    pub dotfiles_only: bool,
    #[arg(long, help = "Only install packages, skip symlinks")]
    pub packages_only: bool,
    #[arg(
        long,
        conflicts_with = "no_prune",
        help = "Uninstall packages deleted from heimdal.yaml without asking"
    )]
    pub prune: bool,
    #[arg(long, help = "Don't check for packages deleted from heimdal.yaml")]
    pub no_prune: bool,
}

#[derive(Args, Default)]
pub struct StatusArgs {
    #[arg(
        long,
        help = "Also report package drift (declared vs. actually installed) for the active profile"
    )]
    pub packages: bool,
}

#[derive(Args, Default)]
pub struct SyncArgs {
    #[arg(short = 'n', long, help = "Preview without making changes")]
    pub dry_run: bool,
    #[arg(
        long,
        conflicts_with = "no_prune",
        help = "Uninstall packages deleted from heimdal.yaml without asking"
    )]
    pub prune: bool,
    #[arg(long, help = "Don't check for packages deleted from heimdal.yaml")]
    pub no_prune: bool,
}

#[derive(Args, Default)]
pub struct DiffArgs {
    #[arg(short, long, help = "Show verbose diff output")]
    pub verbose: bool,
}

#[derive(Args)]
pub struct CommitArgs {
    #[arg(short, long, help = "Commit message")]
    pub message: Option<String>,
    #[arg(short, long, help = "Push after committing")]
    pub push: bool,
    pub files: Vec<String>,
}

#[derive(Args)]
pub struct ImportArgs {
    #[arg(
        short,
        long,
        default_value = "~/.dotfiles",
        help = "Path to existing dotfiles"
    )]
    pub path: String,
    #[arg(
        short,
        long,
        help = "Tool to import from (stow, dotbot, chezmoi, yadm, homesick, auto)"
    )]
    pub from: Option<String>,
    #[arg(short, long, help = "Output path for generated heimdal.yaml")]
    pub output: Option<String>,
    #[arg(long, help = "Preview without writing files")]
    pub preview: bool,
}

#[derive(Args)]
pub struct ValidateArgs {
    #[arg(short, long, help = "Path to heimdal.yaml or heimdal.lua")]
    pub config: Option<String>,
}

#[derive(Args)]
pub struct RollbackArgs {
    #[arg(help = "Commit hash or tag to rollback to (default: previous commit)")]
    pub target: Option<String>,
    #[arg(short = 'n', long, help = "Preview without making changes")]
    pub dry_run: bool,
    #[arg(
        short = 'y',
        long,
        help = "Skip confirmation (this discards uncommitted changes via git reset --hard)"
    )]
    pub force: bool,
}

#[derive(Subcommand)]
pub enum ProfileCmd {
    /// Switch to a different profile
    Switch {
        name: String,
        #[arg(long)]
        no_apply: bool,
    },
    /// List all profiles
    List,
    /// Show profile details
    Show {
        name: Option<String>,
        #[arg(short, long)]
        resolved: bool,
    },
    /// Show current profile
    Current,
    /// Create a new profile
    Create {
        name: String,
        #[arg(long)]
        extends: Option<String>,
    },
    /// Clone an existing profile
    Clone { source: String, dest: String },
    /// Compare two profiles
    Diff {
        profile1: Option<String>,
        profile2: String,
    },
}

#[derive(Subcommand)]
pub enum PackagesCmd {
    /// Add a package
    Add {
        name: String,
        #[arg(short, long)]
        manager: Option<String>,
        #[arg(long)]
        no_install: bool,
        /// App Store numeric ID (required when --manager mas)
        #[arg(long)]
        id: Option<u64>,
    },
    /// Remove a package
    Remove {
        name: String,
        #[arg(long)]
        no_uninstall: bool,
    },
    /// List packages
    List {
        #[arg(short, long)]
        installed: bool,
    },
    /// Search packages
    Search { query: String },
    /// Show package info
    Info { name: String },
    /// Show what the last `heimdal apply` installed, skipped and failed
    Report {
        /// Only show failed packages
        #[arg(long)]
        failed: bool,
        /// Print the report as JSON
        #[arg(long)]
        json: bool,
    },
}

#[derive(Subcommand)]
pub enum TemplateCmd {
    /// Preview rendered template
    Preview {
        src: String,
        #[arg(short, long)]
        profile: Option<String>,
        /// Print real secret values instead of <secret:name>
        #[arg(long)]
        show_secrets: bool,
    },
    /// List all templates
    List,
    /// Show available variables
    Variables {
        #[arg(short, long)]
        profile: Option<String>,
    },
}

#[derive(Subcommand)]
pub enum SecretCmd {
    /// Add or update a secret
    Add {
        name: String,
        #[arg(long)]
        value: Option<String>,
    },
    /// Get a secret value
    Get { name: String },
    /// Remove a secret
    Remove {
        name: String,
        #[arg(short, long)]
        force: bool,
    },
    /// List secret names
    List,
}

#[derive(Subcommand)]
pub enum StateCmd {
    /// Show lock status
    LockInfo,
    /// Force-remove lock
    Unlock {
        #[arg(short, long)]
        force: bool,
    },
    /// Check for file drift
    CheckDrift,
    /// Check for state conflicts
    CheckConflicts,
    /// Show operation history
    History {
        #[arg(short, long, default_value = "10")]
        limit: usize,
    },
}

#[derive(Subcommand)]
pub enum AutoSyncCmd {
    /// Enable background sync
    Enable {
        #[arg(short, long, default_value = "1h")]
        interval: String,
    },
    /// Disable background sync
    Disable,
    /// Show sync status
    Status,
}

#[derive(Subcommand)]
pub enum KeyCmd {
    /// Generate a new random bifrost key and store it in the OS keychain
    Gen {
        /// Replace an existing key; data encrypted with it becomes unreadable
        #[arg(long)]
        force: bool,
    },
    /// Set an existing bifrost key — always prompted interactively to avoid shell history exposure
    Set {
        /// Replace an existing, different key
        #[arg(long)]
        force: bool,
    },
    /// Print the current bifrost key as hex (for backup or copying to another machine)
    Show,
    /// Export key as a passphrase-protected base64url blob (safe to store anywhere)
    Export,
    /// Import a passphrase-protected blob from `heimdal key export`
    Import {
        /// The base64url blob. If omitted, prompted interactively.
        blob: Option<String>,
        /// Replace an existing, different key
        #[arg(long)]
        force: bool,
    },
}

#[derive(Subcommand)]
pub enum HistoryCmd {
    /// Record a command from the shell hook (called by shell integration, not users)
    Record {
        #[arg(long)]
        cmd: String,
        #[arg(long, default_value = "0")]
        exit: i32,
        #[arg(long, default_value = "")]
        dir: String,
        #[arg(long, default_value = "")]
        session: String,
    },
    /// Search history across all machines
    Search {
        /// Filter query (case-insensitive substring). If omitted, opens interactive picker.
        query: Option<String>,
        #[arg(long)]
        interactive: bool,
    },
    /// Print shell integration code to eval in your shell RC file
    ShellInit {
        #[arg(long, default_value = "zsh")]
        shell: String,
    },
    /// Encrypt staging entries and push to the dotfiles repo
    Sync,
    /// Print a stable session ID for this shell instance
    SessionId,
    /// Re-encrypt all history files with a new bifrost key
    Rekey,
}

#[cfg(target_os = "macos")]
#[derive(Subcommand)]
pub enum DefaultsCmd {
    /// Show differences between local and exported defaults
    Diff {
        /// Show all keys, not just conflicts
        #[arg(short, long)]
        all: bool,
    },
    /// Export macOS defaults to dotfiles
    Export {
        /// Specific domains to export (default: all matching)
        domains: Vec<String>,
        #[arg(short = 'n', long)]
        dry_run: bool,
    },
    /// Import defaults from dotfiles to system
    Import {
        /// Specific domains to import (default: all)
        domains: Vec<String>,
        #[arg(short = 'n', long)]
        dry_run: bool,
        /// Skip interactive prompts, import all
        #[arg(short, long)]
        force: bool,
    },
    /// Interactive sync with conflict resolution
    Sync {
        #[arg(short = 'n', long)]
        dry_run: bool,
    },
}

#[derive(Subcommand)]
pub enum ConfigCmd {
    /// Turn heimdal.yaml into heimdal.lua, a programmable config
    Convert {
        /// Path to the YAML config (default: the one in your dotfiles)
        #[arg(short, long)]
        config: Option<String>,
        /// Print the result without changing anything
        #[arg(long)]
        preview: bool,
    },
}
