//! The command line. Each `cmd_*` calls a core and prints its result; this is
//! the only module allowed to print.
#![allow(clippy::print_stdout, clippy::print_stderr)]

use crate::commands::{self, RotateOutcome};
use crate::config::{self, Account, Config};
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
    let json = matches!(
        command,
        Command::List { json: true }
            | Command::Versions { json: true, .. }
            | Command::Set { json: true, .. }
    );
    match dispatch(command, cli.account.as_deref()).await {
        Ok(Outcome::Ok) => 0,
        Ok(Outcome::Incomplete) => 1,
        Err(e) => {
            report_error(&e, json);
            exit_code(&e)
        }
    }
}

/// No subcommand: the TUI when there is a terminal, the help otherwise.
async fn cmd_tui(account: Option<&str>) -> i32 {
    if !std::io::stdout().is_terminal() || !std::io::stdin().is_terminal() {
        let _ = Cli::command().print_help();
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
    match crate::tui::run(&GcpStore::for_account(&acct), &acct.name).await {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("error: {e:#}");
            1
        }
    }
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
    let path = config::config_path();
    let cfg = Config::load_from(&path).map_err(|e| GsecretError::Io(format!("{e:#}")))?;
    match command {
        Command::Account { cmd } => cmd_account(cmd, cfg, &path),
        Command::List { json } => {
            cmd_list(&GcpStore::for_account(cfg.resolve(account)?), json).await
        }
        Command::Versions { secret, json } => {
            cmd_versions(&GcpStore::for_account(cfg.resolve(account)?), &secret, json).await
        }
        Command::Get { secret, version } => {
            cmd_get(
                &GcpStore::for_account(cfg.resolve(account)?),
                &secret,
                &version,
            )
            .await
        }
        Command::Set {
            secret,
            from_file,
            keep_previous,
            allow_empty,
            json,
            stray,
        } => {
            if !stray.is_empty() {
                return Err(GsecretError::Usage(
                    "`gsecret set` takes no value argument: pipe the value on stdin or pass --from-file".into(),
                ));
            }
            let store = GcpStore::for_account(cfg.resolve(account)?);
            let value = read_value(
                from_file.as_deref(),
                std::io::stdin().is_terminal(),
                allow_empty,
            )?;
            cmd_set(&store, &secret, &value, keep_previous, json).await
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
