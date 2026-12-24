//! The command line. Each `cmd_*` calls a core and prints its result; this is
//! the only module allowed to print.
#![allow(clippy::print_stdout, clippy::print_stderr)]

use crate::commands::{self, RotateOutcome};
use crate::config::{self, Account, Config};
use crate::demo::{DemoStore, DEMO_ACCOUNT};
use crate::error::GsecretError;
use crate::secret::SecretValue;
use crate::store::{GcpStore, SecretStore};
use clap::{CommandFactory, Parser, Subcommand};
use serde_json::json;
use std::io::{IsTerminal, Read, Write};
use std::path::PathBuf;

#[derive(Parser)]
#[command(
    name = "gsecret",
    version,
    about = "View and rotate GCP Secret Manager secrets. Run with no arguments for the TUI."
)]
pub struct Cli {
    /// Account to use (see `gsecret account list`)
    #[arg(long, global = true)]
    pub account: Option<String>,
    #[command(subcommand)]
    pub command: Option<Command>,
}

#[derive(Subcommand)]
pub enum Command {
    /// Manage accounts (a gcloud configuration and a project)
    Account {
        #[command(subcommand)]
        cmd: AccountCmd,
    },
    #[command(flatten)]
    Secret(SecretCmd),
    /// Open the TUI, or run a command, over synthetic secrets: no GCP, no config, no login
    Demo {
        #[command(subcommand)]
        cmd: Option<SecretCmd>,
    },
    /// Check for a newer release and install it
    Update {
        /// Only report whether a newer release exists
        #[arg(long)]
        check: bool,
        /// Record the answer in the cache and print nothing (what the notice runs)
        #[arg(long, hide = true)]
        background: bool,
    },
}

/// The commands that read or write secrets, for a real account or the demo.
#[derive(Subcommand)]
pub enum SecretCmd {
    /// List the secrets of the project
    List {
        /// Print the secrets as JSON
        #[arg(long)]
        json: bool,
    },
    /// List the versions of a secret, newest first
    Versions {
        secret: String,
        /// Print the versions as JSON
        #[arg(long)]
        json: bool,
    },
    /// Print a secret's value to stdout, byte for byte
    Get {
        secret: String,
        /// Version number or `latest`
        #[arg(long, default_value = "latest")]
        version: String,
    },
    /// Publish a new version read from stdin or a file, and disable the others
    Set {
        secret: String,
        /// Read the value from this file instead of stdin
        #[arg(long)]
        from_file: Option<PathBuf>,
        /// Leave the previous versions enabled
        #[arg(long)]
        keep_previous: bool,
        /// Allow publishing an empty value
        #[arg(long)]
        allow_empty: bool,
        /// Print the outcome as JSON; an error too, on stdout
        #[arg(long)]
        json: bool,
        /// Catches a value typed as an argument, so clap never echoes it
        #[arg(hide = true, trailing_var_arg = true, allow_hyphen_values = true)]
        stray: Vec<String>,
    },
}

#[derive(Subcommand)]
pub enum AccountCmd {
    /// Add an account; the first one becomes the default
    Add {
        name: String,
        /// gcloud configuration whose credentials are used
        #[arg(long)]
        configuration: String,
        /// GCP project id
        #[arg(long)]
        project: String,
    },
    /// List accounts
    List,
    /// Make an account the default
    Default { name: String },
    /// Remove an account
    Remove { name: String },
}

/// What a command printed and how the process should exit.
pub enum Outcome {
    Ok,
    /// The command ran but left something undone (exit 1).
    Incomplete,
}

/// Parses the arguments and runs the command. Returns the process exit code.
/// `None` means no subcommand was given and the caller opens the TUI.
pub async fn run(cli: Cli) -> i32 {
    let Some(command) = cli.command else {
        return cmd_tui(cli.account.as_deref()).await;
    };
    if let Command::Update { check, background } = command {
        return cmd_update(check, background).await;
    }
    let json = match &command {
        Command::Secret(cmd) | Command::Demo { cmd: Some(cmd) } => wants_json(cmd),
        Command::Account { .. } | Command::Demo { cmd: None } | Command::Update { .. } => false,
    };
    if matches!(command, Command::Demo { cmd: None }) {
        return cmd_demo_tui().await;
    }
    let demo = matches!(command, Command::Demo { .. });
    let result = dispatch(command, cli.account.as_deref()).await;
    if result.is_ok() && !demo && std::io::stderr().is_terminal() {
        notice_after_command();
    }
    match result {
        Ok(Outcome::Ok) => 0,
        Ok(Outcome::Incomplete) => 1,
        Err(e) => {
            report_error(&e, json);
            exit_code(&e)
        }
    }
}

fn wants_json(cmd: &SecretCmd) -> bool {
    matches!(
        cmd,
        SecretCmd::List { json: true }
            | SecretCmd::Versions { json: true, .. }
            | SecretCmd::Set { json: true, .. }
    )
}

/// The TUI needs a terminal on both ends; without one, print the help.
fn no_terminal() -> bool {
    if !std::io::stdout().is_terminal() || !std::io::stdin().is_terminal() {
        let _ = Cli::command().print_help();
        return true;
    }
    false
}

/// No subcommand: the TUI when there is a terminal, the help otherwise.
async fn cmd_tui(account: Option<&str>) -> i32 {
    if no_terminal() {
        return 0;
    }
    let cfg = match Config::load_from(&config::config_path()) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("error: {e:#}");
            return 1;
        }
    };
    let acct = match cfg.resolve(account) {
        Ok(a) => a.clone(),
        Err(e) => {
            report_error(&e, false);
            return exit_code(&e);
        }
    };
    // The check runs detached and writes the cache; the TUI shows what the
    // cache holds and re-reads it once a minute. A thread reaps the child so
    // it is not left a zombie for the whole session
    if let Some(mut child) = crate::update::spawn_check_if_due() {
        std::thread::spawn(move || {
            let _ = child.wait();
        });
    }
    let notices = Some(crate::update::available_notice as fn() -> _);
    match crate::tui::run(&GcpStore::for_account(&acct), &acct.name, notices).await {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("error: {e:#}");
            1
        }
    }
}

/// `gsecret demo`: the TUI over the synthetic project. No config is read.
async fn cmd_demo_tui() -> i32 {
    if no_terminal() {
        return 0;
    }
    match crate::tui::run(&DemoStore::new(), DEMO_ACCOUNT, None).await {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("error: {e:#}");
            1
        }
    }
}

/// After a command, on a terminal only: the notice if the cache knows a newer
/// release, otherwise a detached check when one is due. A script's output,
/// and a pipeline's GitHub traffic, are left alone.
fn notice_after_command() {
    if let Some(notice) = crate::update::available_notice() {
        eprintln!(
            "\n{}",
            crate::update::hint_line(env!("CARGO_PKG_VERSION"), &notice)
        );
    } else {
        // Not reaped: this process exits right after, and the child with it
        // reparents to init
        drop(crate::update::spawn_check_if_due());
    }
}

/// `gsecret update`: asks GitHub, then reports (`--check`) or installs.
async fn cmd_update(check: bool, background: bool) -> i32 {
    use crate::update;
    let Some(ep) = update::endpoints() else {
        let e = GsecretError::Usage(
            "debug build: set GSECRET_GITHUB_API_URL to point `update` at a server".into(),
        );
        report_error(&e, false);
        return exit_code(&e);
    };
    if background {
        let _ = update::check_now(&ep).await;
        return 0;
    }
    let current = env!("CARGO_PKG_VERSION");
    let latest = match update::check_now(&ep).await {
        Ok(v) => v,
        Err(e) => {
            eprintln!("error: {e:#}");
            return 1;
        }
    };
    if !update::is_newer(current, &latest) {
        println!("gsecret v{current} is already the latest version.");
        return 0;
    }
    println!("Update available: v{current} -> v{latest}");
    if check {
        println!("\nRun `{}` to install.", update::command_for_this_copy());
        return 0;
    }
    match update::install::install(&ep, &latest).await {
        Ok(update::install::Attestation::Verified) => println!("Build attestation verified"),
        Ok(update::install::Attestation::Skipped) => {
            let asset = update::platform_slug()
                .map(|slug| update::asset_name(slug, &latest))
                .unwrap_or_default();
            println!("Skipping the build attestation check (needs gh, logged in):");
            println!("  {}", update::install::attestation_command(&asset));
        }
        Err(e) => {
            eprintln!("error: {e:#}");
            return 1;
        }
    }
    println!("Updated gsecret v{current} -> v{latest}.");
    0
}

pub fn exit_code(e: &GsecretError) -> i32 {
    match e {
        GsecretError::Usage(_) => 2,
        _ => 1,
    }
}

fn report_error(e: &GsecretError, json: bool) {
    if json {
        println!(
            "{}",
            json!({"error": {"kind": e.kind(), "message": e.message()}})
        );
    } else {
        eprintln!("error: {e}");
    }
}

async fn dispatch(command: Command, account: Option<&str>) -> Result<Outcome, GsecretError> {
    if let Command::Demo { cmd } = command {
        // `run` opens the TUI for a bare `gsecret demo`
        let Some(cmd) = cmd else {
            return Ok(Outcome::Ok);
        };
        check_stray(&cmd)?;
        return run_secret_cmd(&DemoStore::new(), cmd).await;
    }
    let path = config::config_path();
    let cfg = Config::load_from(&path).map_err(|e| GsecretError::Io(format!("{e:#}")))?;
    match command {
        Command::Account { cmd } => cmd_account(cmd, cfg, &path),
        Command::Secret(cmd) => {
            check_stray(&cmd)?;
            run_secret_cmd(&GcpStore::for_account(cfg.resolve(account)?), cmd).await
        }
        Command::Demo { .. } | Command::Update { .. } => unreachable!("handled above"),
    }
}

/// A value typed after `set <secret>` is refused before anything else runs.
fn check_stray(cmd: &SecretCmd) -> Result<(), GsecretError> {
    match cmd {
        SecretCmd::Set { stray, .. } if !stray.is_empty() => Err(GsecretError::Usage(
            "`gsecret set` takes no value argument: pipe the value on stdin or pass --from-file"
                .into(),
        )),
        _ => Ok(()),
    }
}

async fn run_secret_cmd<S: SecretStore>(
    store: &S,
    cmd: SecretCmd,
) -> Result<Outcome, GsecretError> {
    match cmd {
        SecretCmd::List { json } => cmd_list(store, json).await,
        SecretCmd::Versions { secret, json } => cmd_versions(store, &secret, json).await,
        SecretCmd::Get { secret, version } => cmd_get(store, &secret, &version).await,
        SecretCmd::Set {
            secret,
            from_file,
            keep_previous,
            allow_empty,
            json,
            stray: _,
        } => {
            let value = read_value(
                from_file.as_deref(),
                std::io::stdin().is_terminal(),
                allow_empty,
            )?;
            cmd_set(store, &secret, &value, keep_previous, json).await
        }
    }
}

fn cmd_account(
    cmd: AccountCmd,
    mut cfg: Config,
    path: &std::path::Path,
) -> Result<Outcome, GsecretError> {
    let save = |cfg: &Config| {
        cfg.save_to(path)
            .map_err(|e| GsecretError::Io(format!("{e:#}")))
    };
    match cmd {
        AccountCmd::Add {
            name,
            configuration,
            project,
        } => {
            if cfg.accounts.iter().any(|a| a.name == name) {
                return Err(GsecretError::Usage(format!(
                    "account `{name}` already exists"
                )));
            }
            if name.trim().is_empty()
                || configuration.trim().is_empty()
                || project.trim().is_empty()
            {
                return Err(GsecretError::Usage(
                    "name, --configuration and --project must not be empty".into(),
                ));
            }
            if cfg.accounts.is_empty() && cfg.default_account.is_none() {
                cfg.default_account = Some(name.clone());
            }
            cfg.accounts.push(Account {
                name: name.clone(),
                gcloud_configuration: configuration,
                project,
            });
            save(&cfg)?;
            println!("added account {name}");
        }
        AccountCmd::List => {
            if cfg.accounts.is_empty() {
                println!("no accounts; add one with `gsecret account add <name> --configuration <cfg> --project <p>`");
                return Ok(Outcome::Ok);
            }
            let w = cfg
                .accounts
                .iter()
                .map(|a| a.name.len())
                .max()
                .unwrap_or(4)
                .max(4);
            let wc = cfg
                .accounts
                .iter()
                .map(|a| a.gcloud_configuration.len())
                .max()
                .unwrap_or(13)
                .max(13);
            println!("  {:w$}  {:wc$}  PROJECT", "NAME", "CONFIGURATION");
            for a in &cfg.accounts {
                let mark = if cfg.default_account.as_deref() == Some(a.name.as_str()) {
                    "*"
                } else {
                    " "
                };
                println!(
                    "{mark} {:w$}  {:wc$}  {}",
                    a.name, a.gcloud_configuration, a.project
                );
            }
        }
        AccountCmd::Default { name } => {
            cfg.resolve(Some(&name))?;
            cfg.default_account = Some(name.clone());
            save(&cfg)?;
            println!("default account is now {name}");
        }
        AccountCmd::Remove { name } => {
            cfg.resolve(Some(&name))?;
            cfg.accounts.retain(|a| a.name != name);
            if cfg.default_account.as_deref() == Some(name.as_str()) {
                cfg.default_account = None;
            }
            save(&cfg)?;
            println!("removed account {name}");
        }
    }
    Ok(Outcome::Ok)
}

async fn cmd_list<S: SecretStore>(store: &S, json: bool) -> Result<Outcome, GsecretError> {
    let list = store.list_secrets().await?;
    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&list).unwrap_or_default()
        );
    } else {
        for s in &list {
            println!("{}", s.id);
        }
    }
    Ok(Outcome::Ok)
}

async fn cmd_versions<S: SecretStore>(
    store: &S,
    secret: &str,
    json: bool,
) -> Result<Outcome, GsecretError> {
    let list = store.list_versions(secret).await?;
    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&list).unwrap_or_default()
        );
    } else {
        println!("{:>7}  {:9}  CREATED", "VERSION", "STATE");
        for v in &list {
            println!("{:>7}  {:9}  {}", v.number, v.state.as_str(), v.create_time);
        }
    }
    Ok(Outcome::Ok)
}

async fn cmd_get<S: SecretStore>(
    store: &S,
    secret: &str,
    version: &str,
) -> Result<Outcome, GsecretError> {
    let value = store.access(secret, version).await?;
    let mut out = std::io::stdout().lock();
    out.write_all(value.expose())
        .and_then(|_| out.flush())
        .map_err(|e| GsecretError::Io(format!("failed to write to stdout: {e}")))?;
    Ok(Outcome::Ok)
}

async fn cmd_set<S: SecretStore>(
    store: &S,
    secret: &str,
    value: &SecretValue,
    keep_previous: bool,
    json: bool,
) -> Result<Outcome, GsecretError> {
    let out = commands::rotate(store, secret, value, keep_previous).await?;
    if json {
        println!("{}", rotate_json(&out));
    } else {
        print!("{}", rotate_text(secret, &out));
    }
    Ok(if out.is_complete() {
        Outcome::Ok
    } else {
        Outcome::Incomplete
    })
}

pub fn rotate_json(out: &RotateOutcome) -> serde_json::Value {
    json!({
        "new_version": out.new_version,
        "disabled": out.disabled,
        "failed": out.failed.iter().map(|(n, e)| json!({"version": n, "error": e})).collect::<Vec<_>>(),
        "list_error": out.list_error,
    })
}

pub fn rotate_text(secret: &str, out: &RotateOutcome) -> String {
    let mut s = format!("published {secret} version {}\n", out.new_version);
    if !out.disabled.is_empty() {
        let list: Vec<String> = out.disabled.iter().map(u64::to_string).collect();
        s.push_str(&format!("disabled: {}\n", list.join(", ")));
    }
    for (n, e) in &out.failed {
        s.push_str(&format!("still enabled: {n} (disable failed: {e})\n"));
    }
    if let Some(e) = &out.list_error {
        s.push_str(&format!(
            "could not list versions, so none were disabled; previous versions may still be enabled ({e})\n"
        ));
    }
    s
}

/// The new value: a file's bytes, or stdin's when stdin is not a terminal.
/// A value is never taken from an argument.
pub fn read_value(
    from_file: Option<&std::path::Path>,
    stdin_is_tty: bool,
    allow_empty: bool,
) -> Result<SecretValue, GsecretError> {
    let bytes = match from_file {
        Some(p) => std::fs::read(p)
            .map_err(|e| GsecretError::Io(format!("failed to read {}: {e}", p.display())))?,
        None if stdin_is_tty => {
            return Err(GsecretError::Usage(
                "no value: pipe it on stdin (`... | gsecret set NAME`) or pass --from-file".into(),
            ));
        }
        None => {
            let mut buf = Vec::new();
            std::io::stdin()
                .read_to_end(&mut buf)
                .map_err(|e| GsecretError::Io(format!("failed to read stdin: {e}")))?;
            buf
        }
    };
    if bytes.is_empty() && !allow_empty {
        return Err(GsecretError::Usage(
            "the value is empty; pass --allow-empty to publish it anyway".into(),
        ));
    }
    Ok(SecretValue::new(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn set_from_tty_without_file_exits_2() {
        let err = read_value(None, true, false).unwrap_err();
        assert_eq!(err.kind(), "usage");
        assert_eq!(exit_code(&err), 2);
    }

    #[test]
    fn an_empty_value_is_refused_unless_allowed() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("empty");
        std::fs::write(&f, b"").unwrap();
        assert_eq!(
            read_value(Some(&f), false, false).unwrap_err().kind(),
            "usage"
        );
        assert!(read_value(Some(&f), false, true).unwrap().is_empty());
    }

    #[test]
    fn rotate_text_names_disabled_and_failed() {
        let out = RotateOutcome {
            new_version: 4,
            disabled: vec![3],
            failed: vec![(2, "boom".into())],
            list_error: None,
        };
        let t = rotate_text("s", &out);
        assert!(
            t.contains("version 4") && t.contains("disabled: 3") && t.contains("still enabled: 2")
        );
        assert_eq!(rotate_json(&out)["failed"][0]["version"], 2);
    }
}
