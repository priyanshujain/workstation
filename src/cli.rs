use clap::{Args, Parser, Subcommand, ValueEnum};

#[derive(Parser)]
#[command(name = "wsctl")]
#[command(about = "Margin Workstation: developer control over desktop configuration")]
#[command(version)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Commands,

    /// Increase verbosity (-v, -vv, -vvv)
    #[arg(short, long, action = clap::ArgAction::Count, global = true)]
    pub verbose: u8,

    /// Suppress non-error output
    #[arg(short, long, global = true)]
    pub quiet: bool,
}

#[derive(Subcommand)]
pub enum BackupCommand {
    /// Back up now
    Run,
    /// Replace the local copy of one backup with the stored one
    Restore {
        name: String,
        /// Take only the files this version replaced, instead of the latest copy
        #[arg(long)]
        version: Option<String>,
        /// Don't ask for confirmation
        #[arg(short = 'y', long)]
        yes: bool,
    },
}

#[cfg(target_os = "macos")]
#[derive(Subcommand)]
pub enum PermissionsCommand {
    /// Clear every permission of apps that are no longer installed
    Clean {
        /// Don't ask for confirmation
        #[arg(short = 'y', long)]
        yes: bool,
    },
    /// Clear whole lists, such as contacts or automation; installed apps ask again
    Reset {
        #[arg(required = true)]
        lists: Vec<String>,
        /// Don't ask for confirmation
        #[arg(short = 'y', long)]
        yes: bool,
    },
}

#[derive(Clone, Copy, ValueEnum)]
pub enum ResumableApp {
    /// Agents, each in its old tab or a new one
    Rex,
}

#[derive(Subcommand)]
pub enum TabsCommand {
    /// Tabs that were open before, such as before a restart, with how to resume each agent
    Closed {
        /// How many days back to look
        #[arg(long, default_value_t = 7)]
        days: u64,

        /// List browser tabs too, instead of counting them
        #[arg(long)]
        urls: bool,
    },

    /// Bring back what a restart of one app cut off
    Resume {
        #[arg(value_enum)]
        app: ResumableApp,
    },

    /// Save what is open now (what the background task runs)
    #[command(hide = true)]
    Record,
}

#[derive(Subcommand)]
pub enum UpdatesCommand {
    /// Check now and save the report (what the background task runs)
    Check,
}

#[derive(Subcommand)]
pub enum McpCommand {
    /// Start each user level stdio server and save which ones answer (what the background task runs)
    Check,
}

#[derive(Subcommand)]
pub enum TasksCommand {
    /// Run one task now
    Run { name: String },
}

#[derive(Clone, Copy, ValueEnum)]
pub enum ResourcePeriod {
    Hour,
    Day,
    Week,
    Month,
    Quarter,
}

#[derive(Subcommand)]
pub enum ResourcesCommand {
    /// Start a named recording, such as one run of a local model
    Start { name: String },
    /// Stop the running recording
    Stop,
    /// List recordings, or show what one of them used
    Recordings { name: Option<String> },
}

#[derive(Subcommand)]
pub enum Commands {
    /// Switch to the locked configuration: platform, distro packages, home-manager
    Apply {
        /// Tracked inputs to move with --update; all of them when none are given
        #[arg(requires = "update")]
        inputs: Vec<String>,

        /// Move your tracked repos to their latest commit before switching
        #[arg(short, long)]
        update: bool,

        /// Flake holding the configuration, with an optional #host (defaults to `hostname -s`)
        #[arg(long, default_value_t = default_flake())]
        flake: String,

        /// Build and show what would change without changing anything
        #[arg(short = 'n', long)]
        dry_run: bool,
    },

    /// Check the live machine against the flake; any failure exits nonzero
    Doctor {
        /// Flake holding the configuration, with an optional #host (defaults to `hostname -s`)
        #[arg(long, default_value_t = default_flake())]
        flake: String,
    },

    /// Show where an option or a package is declared, and its value
    Why {
        /// Option path such as `pacman.packages`, or a package name
        query: String,

        /// Flake holding the configuration, with an optional #host (defaults to `hostname -s`)
        #[arg(long, default_value_t = default_flake())]
        flake: String,
    },

    /// Compare every pin with its source: flake inputs, the pacman snapshot, Homebrew
    Outdated {
        /// Flake holding the configuration, with an optional #host (defaults to `hostname -s`)
        #[arg(long, default_value_t = default_flake())]
        flake: String,
    },

    /// What needs updating, and installed tools and packages with known vulnerabilities
    Updates {
        #[command(subcommand)]
        sub: Option<UpdatesCommand>,

        /// Flake holding the configuration, with an optional #host (defaults to `hostname -s`)
        #[arg(long, default_value_t = default_flake(), global = true)]
        flake: String,
    },

    /// Move third-party pins to their latest, then switch
    Upgrade {
        /// Inputs to move; every untracked input when none are given
        inputs: Vec<String>,

        /// Move pacman.snapshot to the newest published snapshot instead of flake inputs
        #[arg(long)]
        snapshot: bool,

        /// Build and show what would change without moving pins or switching
        #[arg(short = 'n', long)]
        dry_run: bool,

        /// Flake holding the configuration, with an optional #host (defaults to `hostname -s`)
        #[arg(long, default_value_t = default_flake())]
        flake: String,
    },

    /// Where the disk went, one line per kind of data
    Disk {
        #[command(subcommand)]
        sub: Option<DiskCommand>,

        /// Rescan instead of reading the cached report, and refresh the cache
        #[arg(long)]
        no_cache: bool,

        /// Rescan only this kind, by its label, and patch the cache (repeatable)
        #[arg(long = "refresh", value_name = "KIND")]
        refresh: Vec<String>,
    },

    /// Back up declared folders, list what is stored or restore it
    Backup {
        #[command(subcommand)]
        sub: Option<BackupCommand>,
    },

    /// What apps use of the CPU, memory, GPU, disk, network and energy, and what is left
    Resources {
        #[command(subcommand)]
        sub: Option<ResourcesCommand>,

        /// How far back the report looks
        #[arg(long, value_enum, default_value = "day")]
        period: ResourcePeriod,
    },

    /// Claude Code user level stdio MCP servers, and whether each one starts
    Mcp {
        #[command(subcommand)]
        sub: McpCommand,
    },

    /// Background tasks Workstation runs, and how each last went
    Tasks {
        #[command(subcommand)]
        sub: Option<TasksCommand>,
    },

    /// Open terminal and browser tabs, with how to resume the agent session in each
    #[command(args_conflicts_with_subcommands = true)]
    Tabs {
        #[command(subcommand)]
        sub: Option<TabsCommand>,

        /// List browser tabs too, instead of counting them
        #[arg(long)]
        urls: bool,
    },

    /// Run the background tasks in the foreground, where there is no menu bar app
    #[command(hide = true)]
    Worker,

    /// Answer the Workstation app on another machine, over standard input and output
    #[command(hide = true)]
    Serve,

    /// Running coding agents, the processes they orphaned and the clones they left
    Agents {
        #[command(subcommand)]
        sub: Option<AgentsCommand>,
    },

    #[cfg(target_os = "macos")]
    /// Remove an application and the support files it leaves behind
    App {
        #[command(subcommand)]
        sub: AppCommand,
    },

    #[cfg(target_os = "macos")]
    /// Point each declared file type at its declared app; macOS asks once per changed type
    DefaultApps {
        /// Don't ask for confirmation
        #[arg(short = 'y', long)]
        yes: bool,
    },

    #[cfg(target_os = "macos")]
    /// Which apps hold macOS privacy permissions, including apps that are gone
    Permissions {
        #[command(subcommand)]
        sub: Option<PermissionsCommand>,
    },

    #[cfg(target_os = "macos")]
    /// Keep the menu bar on a chosen monitor across dock reconnects
    Display {
        #[command(subcommand)]
        sub: DisplayCommand,
    },

    /// Share one Rex tab through a temporary web link, or run the relay
    #[command(args_conflicts_with_subcommands = true)]
    Share {
        #[command(subcommand)]
        sub: Option<Box<ShareCommand>>,

        #[command(flatten)]
        target: ShareArgs,
    },

    #[cfg(target_os = "macos")]
    /// Homebrew packages with size, whether declared, and what uses them
    Packages {
        #[command(subcommand)]
        sub: Option<PackagesCommand>,

        /// Flake holding the configuration, with an optional #host (defaults to `hostname -s`)
        #[arg(long, global = true, default_value_t = default_flake())]
        flake: String,
    },

    /// Manage the wsctl binary itself (uninstall)
    #[command(name = "self", subcommand)]
    SelfCmd(SelfCommand),
}

#[cfg(target_os = "macos")]
#[derive(Subcommand)]
pub enum AppCommand {
    /// Delete an app plus its data, launchd jobs, symlinks and installer receipt
    Remove {
        /// App name as it appears in /Applications, or an absolute .app path
        name: String,

        /// Show what would go without removing anything
        #[arg(short = 'n', long)]
        dry_run: bool,

        /// Erase instead of moving to the Trash
        #[arg(long)]
        purge: bool,

        /// Also remove folders named for the app or its vendor
        #[arg(long)]
        include_likely: bool,

        /// Don't ask for confirmation
        #[arg(short = 'y', long)]
        yes: bool,
    },
}

#[cfg(target_os = "macos")]
#[derive(Subcommand)]
pub enum DisplayCommand {
    /// Show connected displays and their keys
    List,

    /// Move the menu bar back to the pinned panel now
    Apply,

    /// Show what is pinned and whether the launchd job is loaded
    Status,
}

#[derive(Subcommand)]
pub enum DiskCommand {
    /// Print the full disk report
    Browse {
        /// Rescan instead of reading the cached report, and refresh the cache
        #[arg(long)]
        no_cache: bool,
    },

    /// List what is safe to remove, or clean the named items
    Clean {
        /// Ids from the list, or absolute paths inside a listed folder
        items: Vec<String>,

        /// Show what would be cleaned without changing anything
        #[arg(short = 'n', long)]
        dry_run: bool,

        /// Don't ask for confirmation
        #[arg(short = 'y', long)]
        yes: bool,
    },

    /// Every attributed path with its kind, how it comes back, and when it was last used
    List {
        /// Only this kind, by its label (for example "Toolchains")
        #[arg(long)]
        kind: Option<String>,

        /// Rescan instead of reading the cached report, and refresh the cache
        #[arg(long)]
        no_cache: bool,

        /// Rescan only this kind, by its label, and patch the cache (repeatable)
        #[arg(long = "refresh", value_name = "KIND")]
        refresh: Vec<String>,
    },

    /// Rebuild the cached report without a terminal (what the scheduled job runs)
    #[command(hide = true)]
    Refresh,

    /// Build artifacts per project, with how long each has sat idle
    Projects {
        /// Where to look, repeatable (default: ~/Workspace and ~/go/src)
        #[arg(long = "root")]
        roots: Vec<std::path::PathBuf>,

        /// Only clean projects whose sources have not changed in this many days
        #[arg(long, default_value_t = 7)]
        idle_days: u64,

        /// Hide projects with less than this many MB of artifacts
        #[arg(long, default_value_t = 50)]
        min_size_mb: u64,

        /// Remove the eligible artifacts instead of only listing them
        #[arg(long)]
        clean: bool,

        /// With --clean, show what would go without removing anything
        #[arg(short = 'n', long)]
        dry_run: bool,

        /// Don't ask for confirmation
        #[arg(short = 'y', long)]
        yes: bool,

        /// Rescan instead of reading the cached report, and refresh the cache
        #[arg(long)]
        no_cache: bool,
    },
}

#[derive(Args)]
pub struct ShareArgs {
    /// Block to share; asks for a tab number on a terminal when left out
    #[arg(long, requires = "session")]
    pub block: Option<String>,

    /// Session that holds the block
    #[arg(long, requires = "block")]
    pub session: Option<String>,

    /// What guests may do; asks on a terminal when left out
    #[arg(long, value_enum)]
    pub mode: Option<ShareMode>,

    /// Email of a guest who may sign in (repeatable); asks on a terminal when left out
    #[arg(long = "guest", value_name = "EMAIL")]
    pub guests: Vec<String>,

    /// How long the link lives, such as 30m or 2h; asks on a terminal, else 1h
    #[arg(long)]
    pub ttl: Option<String>,
}

#[derive(Clone, Copy, ValueEnum)]
pub enum ShareMode {
    View,
    Input,
}

#[derive(Subcommand)]
pub enum ShareCommand {
    /// List every shared tab on the relay, with guests and watchers
    List,

    /// List shared tabs and guests with the commands that change them
    Manage,

    /// Take a guest off one shared tab, or off every tab
    RemoveGuest {
        /// Guest email
        email: String,

        /// Block of the one tab to take the guest off; every tab when left out
        #[arg(long)]
        block: Option<String>,

        /// Don't ask for confirmation
        #[arg(short = 'y', long)]
        yes: bool,
    },

    /// Make a new password for a guest and print it once; the old one stops working
    ResetPassword {
        /// Guest email
        email: String,

        /// Don't ask for confirmation
        #[arg(short = 'y', long)]
        yes: bool,
    },

    /// Forget a guest: take them off every tab and delete their password
    Forget {
        /// Guest email
        email: String,

        /// Don't ask for confirmation
        #[arg(short = 'y', long)]
        yes: bool,
    },

    /// Stop sharing a tab
    Stop {
        /// Block whose share to stop, on this machine or another
        #[arg(long, conflicts_with = "all")]
        block: Option<String>,

        /// Stop every share from this machine
        #[arg(long)]
        all: bool,
    },

    /// Run one share in the background; Share Tab starts it
    #[command(hide = true)]
    Serve {
        #[command(flatten)]
        target: ShareArgs,
    },

    /// Serve the public side of shares: guest pages and the agent socket
    Relay {
        #[arg(long)]
        viewer_listen: String,

        #[arg(long)]
        agent_listen: String,

        /// Base URL guests open
        #[arg(long)]
        public_url: String,

        /// File holding the secret agents present
        #[arg(long)]
        secret_file: std::path::PathBuf,

        /// Turso database that records every guest prompt
        #[arg(long)]
        db_url: String,

        /// File holding the Turso auth token
        #[arg(long)]
        db_token_file: Option<std::path::PathBuf>,

        /// Header a trusted proxy sets to the client address, such as CF-Connecting-IP
        #[arg(long)]
        trust_proxy_header: Option<String>,
    },
}

#[derive(Subcommand)]
pub enum AgentsCommand {
    /// List orphaned processes, temp clones and unused worktrees without touching them
    Leftovers,

    /// Ask about each leftover, then stop or remove it
    Clean {
        /// Don't ask for confirmation
        #[arg(short = 'y', long)]
        yes: bool,
    },
}

#[cfg(target_os = "macos")]
#[derive(Subcommand)]
pub enum PackagesCommand {
    /// Uninstall packages in dependency order, then run brew autoremove
    Remove {
        /// Package names from the list
        #[arg(required = true)]
        names: Vec<String>,

        /// Show the plan without uninstalling anything
        #[arg(short = 'n', long)]
        dry_run: bool,

        /// Don't ask for confirmation
        #[arg(short = 'y', long)]
        yes: bool,
    },
}

#[derive(Subcommand)]
pub enum SelfCommand {
    /// Uninstall the wsctl binary
    Uninstall {
        /// Don't ask for confirmation
        #[arg(short = 'y', long)]
        yes: bool,

        /// Also remove logs, caches and config
        #[arg(long)]
        purge: bool,
    },
}

fn default_flake() -> String {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| dirs::home_dir().unwrap_or_default().join(".config"))
        .join("home-manager")
        .display()
        .to_string()
}
