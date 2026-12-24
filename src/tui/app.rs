//! TUI state and transitions. No I/O: a key turns into an [`Effect`] that
//! the event loop carries out, and the loop feeds results back in.

use crate::commands::RotateOutcome;
use crate::error::GsecretError;
use crate::gcp::secrets::{SecretMeta, VersionMeta, VersionState};
use crate::secret::{normalize_edited, SecretValue};
use crate::tui::view;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use std::time::{Duration, Instant};

/// A revealed value is hidden again after this long.
pub const REVEAL_FOR: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pane {
    Secrets,
    Versions,
}

#[derive(Debug)]
pub enum Mode {
    Normal,
    Filter,
    Confirm(PendingWrite),
    Notice(String),
    /// The revealed value, full screen.
    View(ValueView),
}

/// Scroll and search state of the full-screen value view.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct ValueView {
    /// First visible row.
    pub scroll: usize,
    pub query: String,
    /// The search prompt is open and keys go to `query`.
    pub typing: bool,
    /// Index of the highlighted match.
    pub current: usize,
}

enum Jump {
    /// The first match at or below the top of the screen.
    First,
    Next,
    Prev,
}

#[derive(Debug, PartialEq)]
pub enum PendingWrite {
    Rotate {
        secret: String,
        value: SecretValue,
        /// The value it replaces, shown as a diff before confirming.
        previous: SecretValue,
        to_disable: usize,
    },
    Disable {
        secret: String,
        number: u64,
    },
}

#[derive(Debug, PartialEq)]
pub enum Effect {
    None,
    Quit,
    /// Reload the list of secrets.
    Refresh,
    LoadVersions(String),
    Reveal {
        secret: String,
        number: u64,
    },
    Copy {
        secret: String,
        number: u64,
    },
    Edit {
        secret: String,
    },
    Execute(PendingWrite),
}

#[derive(Debug)]
pub struct Revealed {
    pub secret: String,
    pub number: u64,
    pub value: SecretValue,
    at: Instant,
}

#[derive(Debug)]
pub struct App {
    pub account: String,
    pub project: String,
    secrets: Vec<SecretMeta>,
    pub secret_sel: usize,
    versions: Option<(String, Vec<VersionMeta>)>,
    pub version_sel: usize,
    pub filter: String,
    pub pane: Pane,
    pub mode: Mode,
    revealed: Option<Revealed>,
    reveal_target: Option<(String, u64)>,
    editing: Option<String>,
    /// Open the view once the value being read arrives.
    view_after_reveal: bool,
    /// Terminal size, for scrolling the view by pages and to a match.
    viewport: (u16, u16),
    /// A one-line message in the footer (loading, copied, ...).
    pub status: Option<String>,
    /// A newer release, shown in the header.
    pub update: Option<crate::update::Notice>,
    /// Where the notice is read from; the demo has none.
    notice_source: Option<fn() -> Option<crate::update::Notice>>,
    notice_read_at: Option<Instant>,
}

/// How often the TUI re-reads the cached release answer, so a check that
/// finishes while it is open shows up without a restart.
const NOTICE_EVERY: Duration = Duration::from_secs(60);

impl App {
    pub fn new(account: String, project: String) -> Self {
        Self {
            account,
            project,
            secrets: Vec::new(),
            secret_sel: 0,
            versions: None,
            version_sel: 0,
            filter: String::new(),
            pane: Pane::Secrets,
            mode: Mode::Normal,
            revealed: None,
            reveal_target: None,
            editing: None,
            view_after_reveal: false,
            viewport: (80, 24),
            status: None,
            update: None,
            notice_source: None,
            notice_read_at: None,
        }
    }

    /// Reads the notice from `source` on the next tick and once a minute after.
    pub fn set_notice_source(&mut self, source: fn() -> Option<crate::update::Notice>) {
        self.notice_source = Some(source);
        self.notice_read_at = None;
    }

    pub fn set_viewport(&mut self, width: u16, height: u16) {
        self.viewport = (width, height);
    }

    pub fn on_key(&mut self, key: KeyEvent) -> Effect {
        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
            return Effect::Quit;
        }
        match std::mem::replace(&mut self.mode, Mode::Normal) {
            Mode::Notice(_) => Effect::None,
            Mode::Confirm(pending) => {
                if key.code == KeyCode::Char('y') {
                    Effect::Execute(pending)
                } else {
                    self.status = Some("cancelled".into());
                    Effect::None
                }
            }
            Mode::Filter => self.on_filter_key(key),
            Mode::Normal => self.on_normal_key(key),
            Mode::View(v) => self.on_view_key(key, v),
        }
    }

    fn on_filter_key(&mut self, key: KeyEvent) -> Effect {
        match key.code {
            KeyCode::Esc => {
                self.filter.clear();
                self.secret_sel = 0;
            }
            KeyCode::Enter => {}
            KeyCode::Backspace => {
                self.filter.pop();
                self.secret_sel = 0;
                self.mode = Mode::Filter;
            }
            KeyCode::Char(c) => {
                self.filter.push(c);
                self.secret_sel = 0;
                self.mode = Mode::Filter;
            }
            _ => self.mode = Mode::Filter,
        }
        Effect::None
    }

    fn on_normal_key(&mut self, key: KeyEvent) -> Effect {
        self.status = None;
        match key.code {
            KeyCode::Char('q') => Effect::Quit,
            KeyCode::Esc => {
                self.hide();
                Effect::None
            }
            KeyCode::Char('j') | KeyCode::Down => {
                self.move_sel(1);
                Effect::None
            }
            KeyCode::Char('k') | KeyCode::Up => {
                self.move_sel(-1);
                Effect::None
            }
            KeyCode::Tab | KeyCode::BackTab => {
                self.pane = match self.pane {
                    Pane::Secrets => Pane::Versions,
                    Pane::Versions => Pane::Secrets,
                };
                Effect::None
            }
            KeyCode::Char('/') => {
                self.pane = Pane::Secrets;
                self.mode = Mode::Filter;
                Effect::None
            }
            KeyCode::Char('R') => Effect::Refresh,
            KeyCode::Enter | KeyCode::Char('l') | KeyCode::Right if self.pane == Pane::Secrets => {
                match self.selected_secret() {
                    Some(id) => Effect::LoadVersions(id.to_string()),
                    None => Effect::None,
                }
            }
            KeyCode::Char('h') | KeyCode::Left => {
                self.pane = Pane::Secrets;
                Effect::None
            }
            KeyCode::Char('r') => {
                if self.revealed.is_some() {
                    self.hide();
                    return Effect::None;
                }
                match self.target_version() {
                    Some((secret, number)) => {
                        self.reveal_target = Some((secret.clone(), number));
                        Effect::Reveal { secret, number }
                    }
                    None => Effect::None,
                }
            }
            KeyCode::Char('v') => {
                if let Some(r) = &self.revealed {
                    self.mode = if r.value.as_text().is_some() {
                        Mode::View(ValueView::default())
                    } else {
                        binary_notice(&r.value)
                    };
                    return Effect::None;
                }
                match self.target_version() {
                    Some((secret, number)) => {
                        self.reveal_target = Some((secret.clone(), number));
                        self.view_after_reveal = true;
                        Effect::Reveal { secret, number }
                    }
                    None => Effect::None,
                }
            }
            KeyCode::Char('y') => match self.target_version() {
                Some((secret, number)) => Effect::Copy { secret, number },
                None => Effect::None,
            },
            KeyCode::Char('e') => {
                if let Some(r) = &self.revealed
                    && r.value.as_text().is_none()
                {
                    self.mode = Mode::Notice(format!(
                        "<binary, {} bytes>: binary values cannot be edited in the TUI; use `gsecret set --from-file`",
                        r.value.len()
                    ));
                    return Effect::None;
                }
                match self.current_secret() {
                    Some(secret) => {
                        self.editing = Some(secret.clone());
                        Effect::Edit { secret }
                    }
                    None => Effect::None,
                }
            }
            KeyCode::Char('x') if self.pane == Pane::Versions => {
                let Some((secret, versions)) = &self.versions else {
                    return Effect::None;
                };
                match versions.get(self.version_sel) {
                    Some(v) if v.state == VersionState::Enabled => {
                        self.mode = Mode::Confirm(PendingWrite::Disable {
                            secret: secret.clone(),
                            number: v.number,
                        });
                    }
                    Some(v) => {
                        self.mode = Mode::Notice(format!(
                            "version {} is {}: only ENABLED versions can be disabled",
                            v.number,
                            v.state.as_str()
                        ));
                    }
                    None => {}
                }
                Effect::None
            }
            _ => Effect::None,
        }
    }

    fn on_view_key(&mut self, key: KeyEvent, mut v: ValueView) -> Effect {
        self.status = None;
        let (width, height) = view::inner_size(self.viewport.0, self.viewport.1);
        let Some(r) = self.revealed.as_mut() else {
            return Effect::None;
        };
        // Reading counts as activity: the value stays while keys come in
        r.at = Instant::now();
        let text = r.value.as_text().unwrap_or("");
        let rows = view::wrap_rows(text, width);
        let max = rows.len().saturating_sub(height);
        let mut effect = Effect::None;
        let mut keep = true;
        if v.typing {
            match key.code {
                KeyCode::Esc => {
                    v.typing = false;
                    v.query.clear();
                }
                KeyCode::Enter => v.typing = false,
                KeyCode::Backspace => {
                    v.query.pop();
                    jump(&mut v, text, &rows, height, Jump::First);
                }
                KeyCode::Char(c) => {
                    v.query.push(c);
                    jump(&mut v, text, &rows, height, Jump::First);
                }
                _ => {}
            }
        } else {
            let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
            match key.code {
                KeyCode::Char('j') | KeyCode::Down => v.scroll += 1,
                KeyCode::Char('k') | KeyCode::Up => v.scroll = v.scroll.saturating_sub(1),
                KeyCode::Char('d') if ctrl => v.scroll += height,
                KeyCode::Char('u') if ctrl => v.scroll = v.scroll.saturating_sub(height),
                KeyCode::PageDown | KeyCode::Char(' ') => v.scroll += height,
                KeyCode::PageUp | KeyCode::Char('b') => {
                    v.scroll = v.scroll.saturating_sub(height);
                }
                KeyCode::Char('g') | KeyCode::Home => v.scroll = 0,
                KeyCode::Char('G') | KeyCode::End => v.scroll = max,
                KeyCode::Char('/') => {
                    v.typing = true;
                    v.query.clear();
                    v.current = 0;
                }
                KeyCode::Char('n') => jump(&mut v, text, &rows, height, Jump::Next),
                KeyCode::Char('N') => jump(&mut v, text, &rows, height, Jump::Prev),
                KeyCode::Char('y') => {
                    effect = Effect::Copy {
                        secret: r.secret.clone(),
                        number: r.number,
                    };
                }
                KeyCode::Esc if !v.query.is_empty() => {
                    v.query.clear();
                    v.current = 0;
                }
                KeyCode::Esc | KeyCode::Char('q') | KeyCode::Char('v') => keep = false,
                KeyCode::Char('r') => {
                    keep = false;
                    self.hide();
                }
                _ => {}
            }
        }
        v.scroll = v.scroll.min(max);
        if keep {
            self.mode = Mode::View(v);
        }
        effect
    }

    /// Hides the value once it has been shown for [`REVEAL_FOR`].
    pub fn on_tick(&mut self, now: Instant) {
        if let Some(r) = &self.revealed
            && now.saturating_duration_since(r.at) >= REVEAL_FOR
        {
            self.hide();
        }
        if let Some(source) = self.notice_source
            && self
                .notice_read_at
                .is_none_or(|at| now.saturating_duration_since(at) >= NOTICE_EVERY)
        {
            self.update = source();
            self.notice_read_at = Some(now);
        }
    }

    pub fn set_secrets(&mut self, v: Vec<SecretMeta>) {
        self.secrets = v;
        let n = self.visible_secrets().len();
        if self.secret_sel >= n {
            self.secret_sel = n.saturating_sub(1);
        }
    }

    pub fn set_versions(&mut self, secret: &str, v: Vec<VersionMeta>) {
        let same = self.versions.as_ref().is_some_and(|(s, _)| s == secret);
        if !same {
            self.version_sel = 0;
            self.hide();
        }
        // A value stays on screen only while its version is still ENABLED:
        // after `x`, or a publish that disabled it, it is no longer the
        // secret's value
        let stale = self.revealed.as_ref().is_some_and(|r| {
            !v.iter()
                .any(|m| m.number == r.number && m.state == VersionState::Enabled)
        });
        if stale {
            self.hide();
        }
        self.version_sel = self.version_sel.min(v.len().saturating_sub(1));
        self.versions = Some((secret.to_string(), v));
        self.pane = Pane::Versions;
    }

    pub fn set_revealed(&mut self, v: SecretValue, now: Instant) {
        let Some((secret, number)) = self.reveal_target.take() else {
            return;
        };
        if std::mem::take(&mut self.view_after_reveal) {
            self.mode = if v.as_text().is_some() {
                Mode::View(ValueView::default())
            } else {
                binary_notice(&v)
            };
        }
        self.revealed = Some(Revealed {
            secret,
            number,
            value: v,
            at: now,
        });
    }

    /// The editor returned `edited` for a value that was `original`.
    pub fn edited(&mut self, original: &SecretValue, edited: Vec<u8>) {
        let value = normalize_edited(original, edited);
        if value.expose() == original.expose() {
            self.editing = None;
            self.mode = Mode::Notice("no changes: nothing to publish".into());
            return;
        }
        let Some(secret) = self.editing.take().or_else(|| self.current_secret()) else {
            return;
        };
        let to_disable = self.enabled_count(&secret);
        self.mode = Mode::Confirm(PendingWrite::Rotate {
            secret,
            value,
            previous: SecretValue::new(original.expose().to_vec()),
            to_disable,
        });
    }

    pub fn fail(&mut self, e: &GsecretError) {
        self.editing = None;
        self.reveal_target = None;
        self.view_after_reveal = false;
        self.status = None;
        self.mode = Mode::Notice(format!("✗ {}: {}", e.kind(), e.message()));
    }

    pub fn notice(&mut self, msg: String) {
        self.mode = Mode::Notice(msg);
    }

    pub fn rotated(&mut self, secret: &str, out: &RotateOutcome) {
        let mut msg = format!("✓ {secret}: published version {}", out.new_version);
        if !out.disabled.is_empty() {
            let list: Vec<String> = out.disabled.iter().map(u64::to_string).collect();
            msg.push_str(&format!("; disabled: {}", list.join(", ")));
        }
        for (n, e) in &out.failed {
            msg.push_str(&format!("\n✗ version {n} is still ENABLED: {e}"));
        }
        if let Some(e) = &out.list_error {
            msg.push_str(&format!(
                "\n✗ could not list the versions, so none was disabled; older ones may still be ENABLED ({e})"
            ));
        }
        self.notice(msg);
    }

    pub fn visible_secrets(&self) -> Vec<&SecretMeta> {
        let needle = self.filter.to_lowercase();
        self.secrets
            .iter()
            .filter(|s| s.id.to_lowercase().contains(&needle))
            .collect()
    }

    pub fn versions(&self) -> Option<(&str, &[VersionMeta])> {
        self.versions
            .as_ref()
            .map(|(s, v)| (s.as_str(), v.as_slice()))
    }

    pub fn revealed(&self) -> Option<&Revealed> {
        self.revealed.as_ref()
    }

    pub fn enabled_count(&self, secret: &str) -> usize {
        match &self.versions {
            Some((s, v)) if s == secret => v
                .iter()
                .filter(|v| v.state == VersionState::Enabled)
                .count(),
            _ => 0,
        }
    }

    fn hide(&mut self) {
        self.revealed = None;
        self.reveal_target = None;
        self.view_after_reveal = false;
        if matches!(self.mode, Mode::View(_)) {
            self.mode = Mode::Normal;
        }
    }

    fn selected_secret(&self) -> Option<&str> {
        self.visible_secrets()
            .get(self.secret_sel)
            .map(|s| s.id.as_str())
    }

    /// The secret the user is looking at: the one whose versions are shown
    /// when the versions pane has focus, else the selected one.
    fn current_secret(&self) -> Option<String> {
        match (&self.pane, &self.versions) {
            (Pane::Versions, Some((s, _))) => Some(s.clone()),
            _ => self.selected_secret().map(str::to_string),
        }
    }

    /// The version `r` and `y` act on: the selected one in the versions
    /// pane, or the newest enabled one of the shown secret from the list.
    /// When there is none, why not, as a notice.
    fn target_version(&mut self) -> Option<(String, u64)> {
        match self.target() {
            Ok(t) => Some(t),
            Err(msg) => {
                self.mode = Mode::Notice(msg);
                None
            }
        }
    }

    fn target(&self) -> Result<(String, u64), String> {
        let Some(secret) = self.current_secret() else {
            return Err("no secret selected".into());
        };
        let loaded = match &self.versions {
            Some((s, v)) if *s == secret => v,
            _ => return Err(format!("press Enter to load the versions of {secret}")),
        };
        let pick = if self.pane == Pane::Versions {
            loaded.get(self.version_sel)
        } else {
            loaded.iter().find(|v| v.state == VersionState::Enabled)
        };
        match pick {
            Some(v) if v.state == VersionState::Enabled => Ok((secret, v.number)),
            Some(v) => Err(format!(
                "version {} is {}: it cannot be read",
                v.number,
                v.state.as_str()
            )),
            None => Err(format!("{secret} has no enabled versions")),
        }
    }

    /// The keys that do something right now, with what they do, in the
    /// order the footer shows them.
    pub fn actions(&self) -> Vec<(&'static str, &'static str)> {
        let mut a = Vec::new();
        let visible = self.visible_secrets().len();
        if visible == 0 && self.filter.is_empty() {
            return vec![("R", "reload"), ("q", "quit")];
        }
        let versions = self.versions.as_ref().map(|(_, v)| v.as_slice());
        let movable = match self.pane {
            Pane::Secrets => visible,
            Pane::Versions => versions.map_or(0, <[_]>::len),
        };
        if movable > 1 {
            a.push(("↑/↓", "move"));
        }
        if self.pane == Pane::Secrets && self.selected_secret().is_some() {
            a.push(("Enter", "versions"));
        }
        if versions.is_some() {
            a.push((
                "Tab",
                match self.pane {
                    Pane::Secrets => "versions",
                    Pane::Versions => "secrets",
                },
            ));
        }
        let binary = self
            .revealed
            .as_ref()
            .is_some_and(|r| r.value.as_text().is_none());
        if self.revealed.is_some() {
            a.push(("r", "hide"));
            if !binary {
                a.push(("v", "full view"));
            }
            a.push(("y", "copy"));
        } else if self.target().is_ok() {
            a.extend([("r", "reveal"), ("v", "view"), ("y", "copy")]);
        }
        if self.current_secret().is_some() && !binary {
            a.push(("e", "edit"));
        }
        if self.pane == Pane::Versions
            && let Some(v) = versions.and_then(|v| v.get(self.version_sel))
            && v.state == VersionState::Enabled
        {
            a.push(("x", "disable"));
        }
        a.extend([("/", "filter"), ("R", "reload"), ("q", "quit")]);
        a
    }

    fn move_sel(&mut self, delta: isize) {
        let (sel, len) = match self.pane {
            Pane::Secrets => {
                let n = self.visible_secrets().len();
                (&mut self.secret_sel, n)
            }
            Pane::Versions => (
                &mut self.version_sel,
                self.versions.as_ref().map_or(0, |(_, v)| v.len()),
            ),
        };
        let before = *sel;
        *sel = sel.saturating_add_signed(delta).min(len.saturating_sub(1));
        if *sel != before {
            self.hide();
        }
    }
}

fn binary_notice(v: &SecretValue) -> Mode {
    Mode::Notice(format!(
        "<binary, {} bytes>: binary values are not shown in the TUI; use `gsecret get`",
        v.len()
    ))
}

/// Moves `v.current` to another match of `v.query` and scrolls it into
/// view: a third of the way down when it was off screen.
fn jump(v: &mut ValueView, text: &str, rows: &[view::VisualRow], height: usize, how: Jump) {
    let matches = view::find_matches(text, &v.query);
    if matches.is_empty() {
        v.current = 0;
        return;
    }
    let row = |m: &view::Match| view::row_of(rows, m.line, m.start);
    v.current = match how {
        Jump::First => matches.iter().position(|m| row(m) >= v.scroll).unwrap_or(0),
        Jump::Next => (v.current + 1) % matches.len(),
        Jump::Prev => (v.current + matches.len() - 1) % matches.len(),
    };
    let r = row(&matches[v.current]);
    if r < v.scroll || r >= v.scroll + height {
        v.scroll = r.saturating_sub(height / 3);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    use std::collections::BTreeMap;
    use std::time::Duration;

    fn key(c: char) -> KeyEvent {
        KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE)
    }

    fn code(k: KeyCode) -> KeyEvent {
        KeyEvent::new(k, KeyModifiers::NONE)
    }

    fn meta(id: &str) -> SecretMeta {
        SecretMeta {
            id: id.into(),
            create_time: String::new(),
            labels: BTreeMap::new(),
        }
    }

    fn ver(number: u64, state: VersionState) -> VersionMeta {
        VersionMeta {
            number,
            state,
            create_time: String::new(),
        }
    }

    fn app_with_versions() -> App {
        let mut app = App::new("dev".into(), "p".into());
        app.set_secrets(vec![meta("s")]);
        app.set_versions(
            "s",
            vec![
                ver(3, VersionState::Enabled),
                ver(2, VersionState::Enabled),
                ver(1, VersionState::Disabled),
            ],
        );
        app
    }

    #[test]
    fn filter_narrows_case_insensitively() {
        let mut app = App::new("dev".into(), "p".into());
        app.set_secrets(vec![meta("DB_PASS"), meta("api-key")]);
        app.on_key(key('/'));
        app.on_key(key('d'));
        app.on_key(key('b'));
        app.on_key(code(KeyCode::Enter));
        let visible: Vec<&str> = app
            .visible_secrets()
            .iter()
            .map(|s| s.id.as_str())
            .collect();
        assert_eq!(visible, ["DB_PASS"]);
    }

    #[test]
    fn selection_stays_inside_the_filtered_list() {
        let mut app = App::new("dev".into(), "p".into());
        app.set_secrets(vec![meta("a1"), meta("b"), meta("c"), meta("a2")]);
        app.on_key(key('/'));
        app.on_key(key('a'));
        app.on_key(code(KeyCode::Enter));
        for _ in 0..3 {
            app.on_key(key('j'));
        }
        assert_eq!(
            app.on_key(code(KeyCode::Enter)),
            Effect::LoadVersions("a2".into())
        );
    }

    #[test]
    fn enter_loads_versions_of_the_selected_secret() {
        let mut app = App::new("dev".into(), "p".into());
        app.set_secrets(vec![meta("a"), meta("b")]);
        app.on_key(key('j'));
        assert_eq!(
            app.on_key(code(KeyCode::Enter)),
            Effect::LoadVersions("b".into())
        );
    }

    #[test]
    fn reveal_asks_for_the_selected_version() {
        let mut app = app_with_versions();
        assert_eq!(app.pane, Pane::Versions);
        app.on_key(key('j'));
        assert_eq!(
            app.on_key(key('r')),
            Effect::Reveal {
                secret: "s".into(),
                number: 2
            }
        );
    }

    #[test]
    fn reveal_hides_after_30_seconds() {
        let mut app = app_with_versions();
        let t0 = Instant::now();
        app.on_key(key('r'));
        app.set_revealed(SecretValue::new(b"hunter2".to_vec()), t0);
        app.on_tick(t0 + Duration::from_secs(29));
        assert!(app.revealed().is_some());
        app.on_tick(t0 + Duration::from_secs(31));
        assert!(app.revealed().is_none());
    }

    #[test]
    fn disabling_the_revealed_version_hides_it() {
        let mut app = app_with_versions();
        app.on_key(key('r'));
        app.set_revealed(SecretValue::new(b"hunter2".to_vec()), Instant::now());
        // What the versions look like after `x` on version 3, or after a
        // publish that disabled it
        app.set_versions(
            "s",
            vec![
                ver(3, VersionState::Disabled),
                ver(2, VersionState::Enabled),
                ver(1, VersionState::Disabled),
            ],
        );
        assert!(app.revealed().is_none());
    }

    #[test]
    fn a_revealed_version_that_is_gone_is_hidden() {
        let mut app = app_with_versions();
        app.on_key(key('r'));
        app.set_revealed(SecretValue::new(b"hunter2".to_vec()), Instant::now());
        app.set_versions("s", vec![ver(2, VersionState::Enabled)]);
        assert!(app.revealed().is_none());
    }

    #[test]
    fn reloading_keeps_a_revealed_version_that_is_still_enabled() {
        let mut app = app_with_versions();
        app.on_key(key('r'));
        app.set_revealed(SecretValue::new(b"hunter2".to_vec()), Instant::now());
        app.set_versions(
            "s",
            vec![
                ver(3, VersionState::Enabled),
                ver(2, VersionState::Disabled),
                ver(1, VersionState::Disabled),
            ],
        );
        assert!(app.revealed().is_some());
    }

    #[test]
    fn r_again_hides_the_value() {
        let mut app = app_with_versions();
        app.on_key(key('r'));
        app.set_revealed(SecretValue::new(b"x".to_vec()), Instant::now());
        assert_eq!(app.on_key(key('r')), Effect::None);
        assert!(app.revealed().is_none());
    }

    #[test]
    fn esc_hides_the_revealed_value() {
        let mut app = app_with_versions();
        app.on_key(key('r'));
        app.set_revealed(SecretValue::new(b"hunter2".to_vec()), Instant::now());
        app.on_key(code(KeyCode::Esc));
        assert!(app.revealed().is_none());
        assert!(matches!(app.mode, Mode::Normal));
    }

    #[test]
    fn edit_unchanged_is_a_notice_not_a_write() {
        let mut app = app_with_versions();
        app.on_key(key('e'));
        app.edited(&SecretValue::new(b"abc".to_vec()), b"abc\n".to_vec());
        assert!(matches!(&app.mode, Mode::Notice(m) if m.contains("no changes")));
    }

    #[test]
    fn edit_changed_asks_for_confirmation_with_disable_count() {
        let mut app = app_with_versions();
        assert_eq!(app.on_key(key('e')), Effect::Edit { secret: "s".into() });
        app.edited(&SecretValue::new(b"abc".to_vec()), b"xyz\n".to_vec());
        match &app.mode {
            Mode::Confirm(PendingWrite::Rotate {
                secret,
                value,
                previous,
                to_disable,
            }) => {
                assert_eq!(secret, "s");
                assert_eq!(*to_disable, 2);
                assert_eq!(value.expose(), b"xyz");
                assert_eq!(previous.expose(), b"abc");
            }
            other => panic!("{other:?}"),
        }
        assert!(matches!(
            app.on_key(key('y')),
            Effect::Execute(PendingWrite::Rotate { .. })
        ));
        assert!(matches!(app.mode, Mode::Normal));
    }

    #[test]
    fn confirm_other_key_cancels() {
        let mut app = app_with_versions();
        app.on_key(key('x'));
        assert!(matches!(
            app.mode,
            Mode::Confirm(PendingWrite::Disable { number: 3, .. })
        ));
        assert_eq!(app.on_key(key('n')), Effect::None);
        assert!(matches!(app.mode, Mode::Normal));
    }

    #[test]
    fn disabling_a_disabled_version_is_refused() {
        let mut app = app_with_versions();
        app.on_key(key('j'));
        app.on_key(key('j'));
        assert_eq!(app.on_key(key('x')), Effect::None);
        assert!(matches!(app.mode, Mode::Notice(_)));
    }

    #[test]
    fn edit_of_binary_value_is_refused() {
        let mut app = app_with_versions();
        app.on_key(key('r'));
        app.set_revealed(SecretValue::new(vec![0xff, 0xfe]), Instant::now());
        assert_eq!(app.on_key(key('e')), Effect::None);
        assert!(matches!(app.mode, Mode::Notice(_)));
    }

    #[test]
    fn auth_error_becomes_a_notice() {
        let mut app = App::new("dev".into(), "p".into());
        app.fail(&GsecretError::Auth(
            "expired; run `gcloud auth login --configuration dev`".into(),
        ));
        assert!(matches!(&app.mode, Mode::Notice(m) if m.contains("gcloud auth login")));
        // Any key dismisses it and the app keeps running
        assert_eq!(app.on_key(key('j')), Effect::None);
        assert!(matches!(app.mode, Mode::Normal));
    }

    #[test]
    fn debug_of_app_never_shows_the_value() {
        let mut app = app_with_versions();
        app.on_key(key('r'));
        app.set_revealed(SecretValue::new(b"hunter2".to_vec()), Instant::now());
        app.on_key(key('e'));
        app.edited(&SecretValue::new(b"abc".to_vec()), b"hunter2".to_vec());
        assert!(!format!("{app:?}").contains("hunter2"));
    }

    #[test]
    fn q_quits_and_tab_switches_pane() {
        let mut app = app_with_versions();
        app.on_key(code(KeyCode::Tab));
        assert_eq!(app.pane, Pane::Secrets);
        assert_eq!(app.on_key(key('q')), Effect::Quit);
    }

    fn lines(n: usize) -> SecretValue {
        let t: Vec<String> = (0..n).map(|i| format!("line{i}")).collect();
        SecretValue::new(t.join("\n").into_bytes())
    }

    /// A revealed 20-line value open in the view; the viewport leaves
    /// 6 text rows (10 high minus header, footer and borders).
    fn app_in_view(value: SecretValue) -> App {
        let mut app = app_with_versions();
        app.set_viewport(20, 10);
        assert!(matches!(
            app.on_key(key('v')),
            Effect::Reveal { number: 3, .. }
        ));
        app.set_revealed(value, Instant::now());
        assert!(matches!(app.mode, Mode::View(_)), "{:?}", app.mode);
        app
    }

    fn view(app: &App) -> &ValueView {
        match &app.mode {
            Mode::View(v) => v,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn v_on_a_revealed_value_opens_the_view_without_reading_again() {
        let mut app = app_with_versions();
        app.on_key(key('r'));
        app.set_revealed(lines(3), Instant::now());
        assert_eq!(app.on_key(key('v')), Effect::None);
        assert_eq!(view(&app).scroll, 0);
    }

    #[test]
    fn view_scrolls_within_bounds() {
        let mut app = app_in_view(lines(20));
        for _ in 0..100 {
            app.on_key(key('j'));
        }
        assert_eq!(view(&app).scroll, 14);
        app.on_key(key('g'));
        assert_eq!(view(&app).scroll, 0);
        app.on_key(code(KeyCode::PageDown));
        assert_eq!(view(&app).scroll, 6);
        app.on_key(key('G'));
        assert_eq!(view(&app).scroll, 14);
        app.on_key(key('k'));
        assert_eq!(view(&app).scroll, 13);
    }

    #[test]
    fn search_jumps_to_matches_and_n_cycles() {
        let mut t: Vec<String> = (0..50).map(|i| format!("line{i}")).collect();
        t[30] = "the KEY is".into();
        t[40] = "another key".into();
        let mut app = app_in_view(SecretValue::new(t.join("\n").into_bytes()));
        app.on_key(key('/'));
        for c in "key".chars() {
            app.on_key(key(c));
        }
        let v = view(&app);
        assert!(v.typing);
        assert_eq!((v.query.as_str(), v.current), ("key", 0));
        assert!(v.scroll <= 30 && 30 < v.scroll + 6, "{v:?}");
        app.on_key(code(KeyCode::Enter));
        assert!(!view(&app).typing);
        app.on_key(key('n'));
        assert_eq!(view(&app).current, 1);
        assert!(view(&app).scroll <= 40 && 40 < view(&app).scroll + 6);
        app.on_key(key('n'));
        assert_eq!(view(&app).current, 0);
        app.on_key(key('N'));
        assert_eq!(view(&app).current, 1);
    }

    #[test]
    fn esc_clears_the_search_then_closes_the_view() {
        let mut app = app_in_view(lines(20));
        app.on_key(key('/'));
        app.on_key(key('x'));
        app.on_key(code(KeyCode::Enter));
        app.on_key(code(KeyCode::Esc));
        assert_eq!(view(&app).query, "");
        app.on_key(code(KeyCode::Esc));
        assert!(matches!(app.mode, Mode::Normal));
        assert!(app.revealed().is_some(), "closing the view keeps the value");
    }

    #[test]
    fn y_in_the_view_copies_the_shown_version() {
        let mut app = app_in_view(lines(2));
        assert_eq!(
            app.on_key(key('y')),
            Effect::Copy {
                secret: "s".into(),
                number: 3
            }
        );
        assert!(matches!(app.mode, Mode::View(_)));
    }

    #[test]
    fn the_timer_closes_the_view_but_keys_keep_it_open() {
        let mut app = app_with_versions();
        app.set_viewport(20, 10);
        app.on_key(key('v'));
        let start = Instant::now().checked_sub(Duration::from_secs(25)).unwrap();
        app.set_revealed(lines(20), start);
        app.on_key(key('j'));
        app.on_tick(start + Duration::from_secs(31));
        assert!(
            app.revealed().is_some(),
            "a key in the view restarts the timer"
        );
        app.on_tick(Instant::now() + REVEAL_FOR);
        assert!(app.revealed().is_none());
        assert!(matches!(app.mode, Mode::Normal));
    }

    #[test]
    fn a_binary_value_does_not_open_the_view() {
        let mut app = app_with_versions();
        app.on_key(key('r'));
        app.set_revealed(SecretValue::new(vec![0xff]), Instant::now());
        app.on_key(key('v'));
        assert!(matches!(app.mode, Mode::Notice(_)));
    }

    fn keys(app: &App) -> Vec<&'static str> {
        app.actions().into_iter().map(|(k, _)| k).collect()
    }

    fn label(app: &App, k: &str) -> &'static str {
        app.actions()
            .into_iter()
            .find(|(key, _)| *key == k)
            .map(|(_, l)| l)
            .unwrap_or_else(|| panic!("no action {k}"))
    }

    #[test]
    fn before_loading_versions_only_enter_and_edit_act_on_the_secret() {
        let mut app = App::new("dev".into(), "p".into());
        app.set_secrets(vec![meta("a"), meta("b")]);
        assert_eq!(keys(&app), ["↑/↓", "Enter", "e", "/", "R", "q"]);
    }

    #[test]
    fn with_one_secret_there_is_nothing_to_move_to() {
        let mut app = App::new("dev".into(), "p".into());
        app.set_secrets(vec![meta("a")]);
        assert!(!keys(&app).contains(&"↑/↓"));
    }

    #[test]
    fn an_enabled_version_can_be_read_copied_and_disabled() {
        let app = app_with_versions();
        assert_eq!(
            keys(&app),
            ["↑/↓", "Tab", "r", "v", "y", "e", "x", "/", "R", "q"]
        );
        assert_eq!(label(&app, "r"), "reveal");
        assert_eq!(label(&app, "Tab"), "secrets");
    }

    #[test]
    fn a_disabled_version_offers_no_read_copy_or_disable() {
        let mut app = app_with_versions();
        app.on_key(key('j'));
        app.on_key(key('j'));
        let k = keys(&app);
        for gone in ["r", "v", "y", "x"] {
            assert!(!k.contains(&gone), "{gone} in {k:?}");
        }
        assert!(k.contains(&"e"));
    }

    #[test]
    fn from_the_list_the_loaded_secret_reads_its_newest_enabled_version() {
        let mut app = app_with_versions();
        app.on_key(code(KeyCode::Tab));
        let k = keys(&app);
        assert!(k.contains(&"r") && k.contains(&"Enter"), "{k:?}");
        assert!(!k.contains(&"x"), "x only acts in the versions pane");
        assert_eq!(label(&app, "Tab"), "versions");
    }

    #[test]
    fn moving_to_a_secret_whose_versions_are_not_loaded_hides_read_actions() {
        let mut app = app_with_versions();
        app.set_secrets(vec![meta("s"), meta("t")]);
        app.on_key(code(KeyCode::Tab));
        app.on_key(key('j'));
        let k = keys(&app);
        assert!(!k.contains(&"r") && !k.contains(&"y"), "{k:?}");
        assert!(k.contains(&"Enter"));
    }

    #[test]
    fn a_revealed_value_offers_to_hide_it() {
        let mut app = app_with_versions();
        app.on_key(key('r'));
        app.set_revealed(SecretValue::new(b"x".to_vec()), Instant::now());
        assert_eq!(label(&app, "r"), "hide");
        assert_eq!(keys(&app).iter().filter(|k| **k == "r").count(), 1);
    }

    #[test]
    fn a_revealed_binary_value_cannot_be_viewed_or_edited() {
        let mut app = app_with_versions();
        app.on_key(key('r'));
        app.set_revealed(SecretValue::new(vec![0xff]), Instant::now());
        let k = keys(&app);
        assert!(!k.contains(&"v") && !k.contains(&"e"), "{k:?}");
        assert!(k.contains(&"y"));
    }

    #[test]
    fn an_empty_project_offers_only_reload_and_quit() {
        let mut app = App::new("dev".into(), "p".into());
        app.set_secrets(Vec::new());
        assert_eq!(keys(&app), ["R", "q"]);
    }

    static READS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

    fn counting_source() -> Option<crate::update::Notice> {
        READS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Some(crate::update::Notice {
            latest: "0.3.0".into(),
            command: "gsecret update".into(),
        })
    }

    #[test]
    fn tick_rereads_notice_after_a_minute() {
        use std::sync::atomic::Ordering::SeqCst;
        let mut app = App::new("dev".into(), "p".into());
        app.set_notice_source(counting_source);
        let start = READS.load(SeqCst);
        let t0 = Instant::now();
        app.on_tick(t0);
        assert_eq!(READS.load(SeqCst), start + 1);
        assert_eq!(app.update.as_ref().unwrap().latest, "0.3.0");
        app.on_tick(t0 + Duration::from_secs(30));
        assert_eq!(READS.load(SeqCst), start + 1);
        app.on_tick(t0 + Duration::from_secs(61));
        assert_eq!(READS.load(SeqCst), start + 2);
    }

    #[test]
    fn without_a_source_there_is_no_notice() {
        let mut app = App::new("dev".into(), "p".into());
        app.on_tick(Instant::now());
        assert!(app.update.is_none());
    }
}
