//! The terminal UI: an event loop that turns each [`app::Effect`] into calls
//! to the same cores the CLI uses and feeds the results back to the state.

pub mod app;
pub mod diff;
pub mod ui;
pub mod view;

use crate::commands;
use crate::error::GsecretError;
use crate::gcp::secrets::VersionState;
use crate::secret::SecretValue;
use crate::store::SecretStore;
use crate::{clipboard, editor};
use app::{App, Effect, PendingWrite};
use crossterm::event::{self, Event, KeyEventKind};
use ratatui::DefaultTerminal;
use std::time::{Duration, Instant};

const TICK: Duration = Duration::from_millis(250);

/// Opens the TUI over `store`; `account` is the name the header shows.
/// `notices` reads the new-version notice, and is `None` for the demo.
pub async fn run<S: SecretStore>(
    store: &S,
    account: &str,
    notices: Option<fn() -> Option<crate::update::Notice>>,
) -> anyhow::Result<()> {
    // ratatui::init enters the alternate screen and installs a panic hook
    // that restores the terminal before the panic message is printed
    let mut terminal = ratatui::init();
    let result = event_loop(&mut terminal, store, account, notices).await;
    ratatui::restore();
    result
}

async fn event_loop<S: SecretStore>(
    terminal: &mut DefaultTerminal,
    store: &S,
    account: &str,
    notices: Option<fn() -> Option<crate::update::Notice>>,
) -> anyhow::Result<()> {
    let mut app = App::new(account.to_string(), store.project().to_string());
    if let Some(source) = notices {
        app.set_notice_source(source);
    }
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
            pending = execute(effect, store, &mut app, terminal).await?;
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
async fn execute<S: SecretStore>(
    effect: Effect,
    store: &S,
    app: &mut App,
    terminal: &mut DefaultTerminal,
) -> anyhow::Result<Option<Effect>> {
    match effect {
        Effect::None | Effect::Quit => {}
        Effect::Refresh => match store.list_secrets().await {
            Ok(list) => app.set_secrets(list),
            Err(e) => app.fail(&e),
        },
        Effect::LoadVersions(secret) => match store.list_versions(&secret).await {
            Ok(v) => app.set_versions(&secret, v),
            Err(e) => app.fail(&e),
        },
        Effect::Reveal { secret, number } => {
            match store.access(&secret, &number.to_string()).await {
                Ok(v) => app.set_revealed(v, Instant::now()),
                Err(e) => app.fail(&e),
            }
        }
        Effect::Copy { secret, number } => {
            let copied = match store.access(&secret, &number.to_string()).await {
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
            if let Err(e) = edit(store, &secret, app, terminal).await? {
                app.fail(&e);
            }
        }
        Effect::Execute(PendingWrite::Rotate { secret, value, .. }) => {
            match commands::rotate(store, &secret, &value, false).await {
                Ok(out) => {
                    app.rotated(&secret, &out);
                    return Ok(Some(Effect::LoadVersions(secret)));
                }
                Err(e) => app.fail(&e),
            }
        }
        Effect::Execute(PendingWrite::Disable { secret, number }) => {
            match store.disable_version(&secret, number).await {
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
async fn edit<S: SecretStore>(
    store: &S,
    secret: &str,
    app: &mut App,
    terminal: &mut DefaultTerminal,
) -> anyhow::Result<Result<(), GsecretError>> {
    let versions = match store.list_versions(secret).await {
        Ok(v) => v,
        Err(e) => return Ok(Err(e)),
    };
    let newest = versions
        .iter()
        .find(|v| v.state == VersionState::Enabled)
        .map(|v| v.number);
    app.set_versions(secret, versions);
    let original = match newest {
        Some(n) => match store.access(secret, &n.to_string()).await {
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
