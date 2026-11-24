//! The terminal UI: an event loop that turns each [`app::Effect`] into calls
//! to the same cores the CLI uses and feeds the results back to the state.

pub mod app;
pub mod diff;
pub mod ui;
pub mod view;

use crate::commands;
use crate::config::Account;
use crate::error::GsecretError;
use crate::gcp::client::GcpClient;
use crate::gcp::secrets::{self, VersionState};
use crate::secret::SecretValue;
use crate::{clipboard, editor};
use app::{App, Effect, PendingWrite};
use crossterm::event::{self, Event, KeyEventKind};
use ratatui::DefaultTerminal;
use std::time::{Duration, Instant};

const TICK: Duration = Duration::from_millis(250);

pub async fn run(acct: &Account) -> anyhow::Result<()> {
    // ratatui::init enters the alternate screen and installs a panic hook
    // that restores the terminal before the panic message is printed
    let mut terminal = ratatui::init();
    let result = event_loop(&mut terminal, acct).await;
    ratatui::restore();
    result
}

async fn event_loop(terminal: &mut DefaultTerminal, acct: &Account) -> anyhow::Result<()> {
    let client = GcpClient::for_account(acct);
    let mut app = App::new(acct.name.clone(), acct.project.clone());
    let mut pending = Some(Effect::Refresh);
    loop {
        if let Some(effect) = pending.take() {
            if matches!(effect, Effect::Quit) {
                return Ok(());
            }
            if let Some(label) = busy_label(&effect) {
                app.status = Some(label);
                terminal.draw(|f| ui::draw(f, &app))?;
            }
            pending = execute(effect, &client, acct, &mut app, terminal).await?;
            // A busy label is cleared once its effect is done
            if app.status.as_deref().is_some_and(|s| s.ends_with('…')) {
                app.status = None;
            }
            continue;
        }
        app.on_tick(Instant::now());
        let size = terminal.size()?;
        app.set_viewport(size.width, size.height);
        terminal.draw(|f| ui::draw(f, &app))?;
        if event::poll(TICK)?
            && let Event::Key(key) = event::read()?
            && key.kind == KeyEventKind::Press
        {
            let effect = app.on_key(key);
            if !matches!(effect, Effect::None) {
                pending = Some(effect);
            }
        }
    }
}

fn busy_label(effect: &Effect) -> Option<String> {
    Some(match effect {
        Effect::Refresh => "loading secrets…".into(),
        Effect::LoadVersions(s) => format!("loading the versions of {s}…"),
        Effect::Reveal { .. } => "reading the value…".into(),
        Effect::Copy { .. } => "copying…".into(),
        Effect::Edit { .. } => "opening the editor…".into(),
        Effect::Execute(_) => "publishing…".into(),
        Effect::None | Effect::Quit => return None,
    })
}

/// Carries out one effect. Errors from GCP become notices; only terminal
/// I/O errors end the loop. Returns a follow-up effect, if any.
async fn execute(
    effect: Effect,
    c: &GcpClient,
    acct: &Account,
    app: &mut App,
    terminal: &mut DefaultTerminal,
) -> anyhow::Result<Option<Effect>> {
    let project = acct.project.as_str();
    match effect {
        Effect::None | Effect::Quit => {}
        Effect::Refresh => match secrets::list_secrets(c, project).await {
            Ok(list) => app.set_secrets(list),
            Err(e) => app.fail(&e),
        },
        Effect::LoadVersions(secret) => match secrets::list_versions(c, project, &secret).await {
            Ok(v) => app.set_versions(&secret, v),
            Err(e) => app.fail(&e),
        },
        Effect::Reveal { secret, number } => {
            match secrets::access(c, project, &secret, &number.to_string()).await {
                Ok(v) => app.set_revealed(v, Instant::now()),
                Err(e) => app.fail(&e),
            }
        }
        Effect::Copy { secret, number } => {
            let copied = match secrets::access(c, project, &secret, &number.to_string()).await {
                Ok(v) => clipboard::copy(&v),
                Err(e) => Err(e),
            };
            match copied {
                Ok(()) => {
                    app.status = Some(format!(
                        "✓ copied {secret} version {number} to the clipboard (it is not cleared automatically)"
                    ));
                }
                Err(e) => app.fail(&e),
            }
        }
        Effect::Edit { secret } => {
            if let Err(e) = edit(c, project, &secret, app, terminal).await? {
                app.fail(&e);
            }
        }
        Effect::Execute(PendingWrite::Rotate { secret, value, .. }) => {
            match commands::rotate(c, project, &secret, &value, false).await {
                Ok(out) => {
                    app.rotated(&secret, &out);
                    return Ok(Some(Effect::LoadVersions(secret)));
                }
                Err(e) => app.fail(&e),
            }
        }
        Effect::Execute(PendingWrite::Disable { secret, number }) => {
            match secrets::disable_version(c, project, &secret, number).await {
                Ok(_) => {
                    app.notice(format!("✓ {secret}: version {number} disabled"));
                    return Ok(Some(Effect::LoadVersions(secret)));
                }
                Err(e) => app.fail(&e),
            }
        }
    }
    Ok(None)
}

/// Loads the versions (for the confirm count), fetches the newest enabled
/// value, and hands it to the editor with the screen suspended. The outer
/// `Result` is terminal I/O; the inner one is a GCP or editor failure.
async fn edit(
    c: &GcpClient,
    project: &str,
    secret: &str,
    app: &mut App,
    terminal: &mut DefaultTerminal,
) -> anyhow::Result<Result<(), GsecretError>> {
    let versions = match secrets::list_versions(c, project, secret).await {
        Ok(v) => v,
        Err(e) => return Ok(Err(e)),
    };
    let newest = versions
        .iter()
        .find(|v| v.state == VersionState::Enabled)
        .map(|v| v.number);
    app.set_versions(secret, versions);
    let original = match newest {
        Some(n) => match secrets::access(c, project, secret, &n.to_string()).await {
            Ok(v) => v,
            Err(e) => return Ok(Err(e)),
        },
        None => SecretValue::new(Vec::new()),
    };
    if original.as_text().is_none() {
        app.notice(format!(
            "<binary, {} bytes>: binary values cannot be edited in the TUI; use `gsecret set {secret} --from-file <path>`",
            original.len()
        ));
        return Ok(Ok(()));
    }
    suspend()?;
    let edited = editor::edit(&original);
    resume(terminal)?;
    match edited {
        Ok(bytes) => {
            app.edited(&original, bytes);
            Ok(Ok(()))
        }
        Err(e) => Ok(Err(e)),
    }
}

// Hand the terminal to the editor, and take it back
fn suspend() -> std::io::Result<()> {
    crossterm::terminal::disable_raw_mode()?;
    crossterm::execute!(std::io::stdout(), crossterm::terminal::LeaveAlternateScreen)
}

// A fresh Terminal has empty buffers, so the next draw repaints every cell.
// `Terminal::clear` would do the same but asks the terminal for the cursor
// position, which not every terminal answers in time.
fn resume(terminal: &mut DefaultTerminal) -> std::io::Result<()> {
    crossterm::execute!(
        std::io::stdout(),
        crossterm::terminal::EnterAlternateScreen,
        crossterm::terminal::Clear(crossterm::terminal::ClearType::All),
        crossterm::cursor::Hide
    )?;
    crossterm::terminal::enable_raw_mode()?;
    *terminal = ratatui::Terminal::new(ratatui::backend::CrosstermBackend::new(std::io::stdout()))?;
    Ok(())
}
