mod cli;
mod commands;
mod elevate;

use clap::Parser;
use tracing_subscriber::EnvFilter;

use std::io::IsTerminal;

use cli::{
    AgentsCommand, BackupCommand, Cli, Commands, DiskCommand, McpCommand, ResourcePeriod,
    ResourcesCommand, SelfCommand, ShareCommand, ShareMode, TabsCommand, TasksCommand,
    UpdatesCommand,
};
#[cfg(target_os = "macos")]
use cli::{AppCommand, DisplayCommand, PackagesCommand, PermissionsCommand};

fn use_askpass_without_terminal() {
    if std::io::stdin().is_terminal()
        || wsctl_core::privilege::unattended()
        || std::env::var_os("SUDO_ASKPASS").is_some()
    {
        return;
    }
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let askpass = exe.with_file_name("wsctl-askpass");
    if askpass.is_file() {
        // SAFETY: runs first in main, before any thread exists.
        unsafe { std::env::set_var("SUDO_ASKPASS", askpass) };
    }
}

fn use_packaged_tools() {
    let Some(tools) = wsctl_core::packaged::value("WORKSTATION_TOOLS") else {
        return;
    };
    let mut path = std::env::var_os("PATH").unwrap_or_default();
    path.push(":");
    path.push(tools);
    // SAFETY: runs first in main, before any thread exists.
    unsafe { std::env::set_var("PATH", path) };
}

fn main() -> anyhow::Result<()> {
    // Rust ignores SIGPIPE, so println! panics once a reader goes away and
    // `wsctl disk browse | head` ends in a backtrace instead of quietly.
    unsafe { libc::signal(libc::SIGPIPE, libc::SIG_DFL) };
    use_askpass_without_terminal();
    use_packaged_tools();

    let cli = Cli::parse();

    let filter = match cli.verbose {
        0 if cli.quiet => "error",
        0 => "warn",
        1 => "info",
        2 => "debug",
        _ => "trace",
    };

    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::new(filter))
        .without_time()
        .init();

    match cli.command {
        Commands::Apply {
            inputs,
            update,
            flake,
            dry_run,
        } => {
            let target = commands::apply::Target::parse(&flake)?;
            let pins = update.then_some(commands::pins::Pins::Tracked);
            commands::apply::sync(&target, pins, &inputs, dry_run)?;
        }
        Commands::Doctor { flake } => {
            let target = commands::apply::Target::parse(&flake)?;
            if !commands::doctor::run(&target)? {
                std::process::exit(1);
            }
        }
        Commands::Why { query, flake } => {
            commands::why::run(&commands::apply::Target::parse(&flake)?, &query)?;
        }
        Commands::Outdated { flake } => {
            commands::outdated::run(&commands::apply::Target::parse(&flake)?)?;
        }
        Commands::Mcp {
            sub: McpCommand::Check,
        } => commands::mcp::check()?,
        Commands::Updates { sub, flake } => match sub {
            None => commands::updates::show()?,
            Some(UpdatesCommand::Check) => commands::updates::check(&flake)?,
        },
        Commands::Upgrade {
            inputs,
            snapshot,
            dry_run,
            flake,
        } => {
            let target = commands::apply::Target::parse(&flake)?;
            commands::upgrade::run(&target, &inputs, snapshot, dry_run)?;
        }
        Commands::Disk {
            sub,
            no_cache,
            refresh,
        } => {
            let cache_missing = || disk::report::load(std::time::SystemTime::now()).is_none();
            let walks = match &sub {
                None => no_cache || !refresh.is_empty() || cache_missing(),
                Some(DiskCommand::List {
                    no_cache, refresh, ..
                }) => *no_cache || !refresh.is_empty() || cache_missing(),
                Some(DiskCommand::Browse { no_cache }) => *no_cache || cache_missing(),
                Some(
                    DiskCommand::Clean { .. } | DiskCommand::Refresh | DiskCommand::Projects { .. },
                ) => false,
            };
            if walks {
                elevate::rerun_as_root();
            }
            if let Some(notice) = disk::report::privileged_notice() {
                tracing::info!("{notice}");
            }
            match sub {
                None => commands::disk::summary(no_cache, &refresh)?,
                Some(DiskCommand::Browse { no_cache }) => commands::audit::run_report(no_cache)?,
                Some(DiskCommand::Clean {
                    items,
                    dry_run,
                    yes,
                }) => commands::disk_clean::run(&items, dry_run, yes)?,
                Some(DiskCommand::Refresh) => {
                    elevate::rerun_as_root_without_password();
                    commands::disk::refresh()?
                }
                Some(DiskCommand::List {
                    kind,
                    no_cache,
                    refresh,
                }) => commands::disk::list(kind.as_deref(), no_cache, &refresh)?,
                Some(DiskCommand::Projects {
                    roots,
                    idle_days,
                    min_size_mb,
                    clean,
                    dry_run,
                    yes,
                    no_cache,
                }) => {
                    commands::projects::run(commands::projects::Options {
                        roots,
                        idle_days,
                        min_size_mb,
                        clean,
                        dry_run,
                        yes,
                        no_cache,
                    })?;
                }
            }
        }
        Commands::Backup { sub } => match sub {
            None => commands::backup::list()?,
            Some(BackupCommand::Run) => commands::backup::run()?,
            Some(BackupCommand::Restore { name, version, yes }) => {
                commands::backup::restore(&name, version.as_deref(), yes)?
            }
        },
        Commands::Resources { sub, period } => match sub {
            None => commands::resources::show(resource_period(period))?,
            Some(ResourcesCommand::Start { name }) => commands::resources::start(&name)?,
            Some(ResourcesCommand::Stop) => commands::resources::stop()?,
            Some(ResourcesCommand::Recordings { name }) => {
                commands::resources::recordings(name.as_deref())?
            }
        },
        Commands::Tasks { sub } => match sub {
            None => commands::tasks::list()?,
            Some(TasksCommand::Run { name }) => commands::tasks::run(&name)?,
        },
        Commands::Tabs { sub, urls } => match sub {
            None => commands::tabs::open(urls)?,
            Some(TabsCommand::Closed { days, urls }) => commands::tabs::closed(days, urls)?,
            Some(TabsCommand::Resume { app }) => commands::tabs::resume(app)?,
            Some(TabsCommand::Record) => commands::tabs::record()?,
        },
        Commands::Worker => commands::tasks::work()?,
        Commands::Serve => commands::serve::run(),
        Commands::Agents { sub } => match sub {
            None => commands::agents::list()?,
            Some(AgentsCommand::Leftovers) => commands::agents::leftovers()?,
            Some(AgentsCommand::Clean { yes }) => commands::agents::clean(yes)?,
        },
        #[cfg(target_os = "macos")]
        Commands::Display { sub } => match sub {
            DisplayCommand::List => commands::display::list()?,
            DisplayCommand::Apply => commands::display::apply()?,
            DisplayCommand::Status => commands::display::status()?,
        },
        #[cfg(target_os = "macos")]
        Commands::DefaultApps { yes } => commands::default_apps::run(yes)?,
        #[cfg(target_os = "macos")]
        Commands::Permissions { sub } => match sub {
            None => commands::permissions::list()?,
            Some(PermissionsCommand::Clean { yes }) => commands::permissions::clean(yes)?,
            Some(PermissionsCommand::Reset { lists, yes }) => {
                commands::permissions::reset(&lists, yes)?
            }
        },
        #[cfg(target_os = "macos")]
        Commands::App { sub } => match sub {
            AppCommand::Remove {
                name,
                dry_run,
                purge,
                include_likely,
                yes,
            } => commands::app::remove(name, dry_run, purge, include_likely, yes)?,
        },
        Commands::Share { sub, target } => match sub {
            None => commands::share::share(share_target(target))?,
            Some(sub) => match *sub {
                ShareCommand::List => commands::share::list()?,
                ShareCommand::Manage => commands::share::manage()?,
                ShareCommand::RemoveGuest { email, block, yes } => {
                    commands::share::remove_guest(&email, block.as_deref(), yes)?
                }
                ShareCommand::ResetPassword { email, yes } => {
                    commands::share::reset_password(&email, yes)?
                }
                ShareCommand::Forget { email, yes } => commands::share::forget(&email, yes)?,
                ShareCommand::Stop { block, all } => commands::share::stop(block, all)?,
                ShareCommand::Serve { target } => commands::share::serve(share_target(target))?,
                ShareCommand::Relay {
                    viewer_listen,
                    agent_listen,
                    public_url,
                    secret_file,
                    db_url,
                    db_token_file,
                    trust_proxy_header,
                } => {
                    let config = share_relay::RelayConfig {
                        viewer_listen,
                        agent_listen,
                        public_url,
                        secret: String::new(),
                        db_url,
                        db_token_file,
                        trust_proxy_header,
                    };
                    commands::share::relay(config, &secret_file)?;
                }
            },
        },
        #[cfg(target_os = "macos")]
        Commands::Packages { sub, flake } => {
            let target = commands::apply::Target::parse(&flake)?;
            match sub {
                None => commands::packages::list(&target)?,
                Some(PackagesCommand::Remove {
                    names,
                    dry_run,
                    yes,
                }) => commands::packages::remove(&target, &names, dry_run, yes)?,
            }
        }
        Commands::SelfCmd(sub) => match sub {
            SelfCommand::Uninstall { yes, purge } => commands::self_cmd::uninstall(yes, purge)?,
        },
    }

    Ok(())
}

fn resource_period(period: ResourcePeriod) -> usage::Period {
    match period {
        ResourcePeriod::Hour => usage::Period::Hour,
        ResourcePeriod::Day => usage::Period::Day,
        ResourcePeriod::Week => usage::Period::Week,
        ResourcePeriod::Month => usage::Period::Month,
        ResourcePeriod::Quarter => usage::Period::Quarter,
    }
}

fn share_target(target: cli::ShareArgs) -> commands::share::Target {
    commands::share::Target {
        block: target.block,
        session: target.session,
        mode: target.mode.map(protocol_mode),
        guests: target.guests,
        ttl: target.ttl,
    }
}

fn protocol_mode(mode: ShareMode) -> share_protocol::Mode {
    match mode {
        ShareMode::View => share_protocol::Mode::View,
        ShareMode::Input => share_protocol::Mode::Input,
    }
}
