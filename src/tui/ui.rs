//! Drawing. Reads the [`App`] and nothing else.

use crate::gcp::secrets::VersionState;
use crate::secret::SecretValue;
use crate::tui::app::{App, Mode, Pane, PendingWrite, ValueView};
use crate::tui::diff::{around_changes, diff_lines, DiffLine, Shown};
use crate::tui::view;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{
    Block, Cell, Clear, List, ListItem, ListState, Paragraph, Row, Scrollbar, ScrollbarOrientation,
    ScrollbarState, Table, TableState, Wrap,
};
use ratatui::Frame;
use unicode_width::UnicodeWidthChar;

const MASK: &str = "••••••••";

pub fn draw(f: &mut Frame, app: &App) {
    // The view's own footer is one line: view::inner_size counts on it
    let footer_lines = match app.mode {
        Mode::View(_) => Vec::new(),
        _ => footer_lines(app, usize::from(f.area().width)),
    };
    let footer_h = u16::try_from(footer_lines.len().clamp(1, 3)).unwrap_or(1);
    let [header, body, footer] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Min(5),
        Constraint::Length(footer_h),
    ])
    .areas(f.area());

    f.render_widget(Paragraph::new(header_line(app, header.width)), header);

    if let Mode::View(v) = &app.mode {
        draw_view(f, app, v, body);
        draw_view_footer(f, app, v, footer);
        return;
    }

    let [left, right] =
        Layout::horizontal([Constraint::Percentage(40), Constraint::Percentage(60)]).areas(body);
    draw_secrets(f, app, left);
    let [versions, value] =
        Layout::vertical([Constraint::Min(4), Constraint::Length(8)]).areas(right);
    draw_versions(f, app, versions);
    draw_value(f, app, value);
    draw_footer(f, footer_lines, footer);

    match &app.mode {
        Mode::Confirm(p) => draw_confirm(f, app, p),
        Mode::Notice(msg) => draw_notice(f, msg),
        Mode::Normal | Mode::Filter | Mode::View(_) => {}
    }
}

/// One-column symbols that every common terminal font draws, so the state
/// reads at a glance without relying on colour alone.
fn state_icon(s: VersionState) -> &'static str {
    match s {
        VersionState::Enabled => "●",
        VersionState::Disabled => "○",
        VersionState::Destroyed => "✗",
        VersionState::Unknown => "?",
    }
}

fn pane_block(title: String, focused: bool) -> Block<'static> {
    let style = if focused {
        Style::new().fg(Color::Cyan)
    } else {
        Style::new().fg(Color::DarkGray)
    };
    Block::bordered().title(title).border_style(style)
}

fn highlight() -> Style {
    Style::new().add_modifier(Modifier::REVERSED)
}

/// The name, the account and the project, and at the right end a newer
/// release in yellow with the command that installs it. A narrow line keeps
/// only the version, and one narrower still drops the notice.
fn header_line(app: &App, width: u16) -> Line<'static> {
    let context = format!(" account {} \u{b7} project {}", app.account, app.project);
    let mut spans = vec![
        Span::styled(
            " gsecret ",
            Style::new().add_modifier(Modifier::BOLD).fg(Color::Cyan),
        ),
        Span::raw(context.clone()),
    ];
    let Some(notice) = &app.update else {
        return Line::from(spans);
    };
    let used = " gsecret ".chars().count() + context.chars().count();
    let width = usize::from(width);
    let version = format!("\u{2191} v{}", notice.latest);
    let command = format!(" \u{b7} {}", notice.command);
    // One cell between the context and the notice, one after it
    let fits = |cells: usize| used + cells + 2 <= width;
    let full = version.chars().count() + command.chars().count();
    let tail: Vec<Span<'static>> = if fits(full) {
        vec![
            Span::styled(version, Style::new().fg(Color::Yellow)),
            Span::styled(command, Style::new().fg(Color::DarkGray)),
        ]
    } else if fits(version.chars().count()) {
        vec![Span::styled(version, Style::new().fg(Color::Yellow))]
    } else {
        return Line::from(spans);
    };
    let tail_cells: usize = tail.iter().map(|s| s.content.chars().count()).sum();
    spans.push(Span::raw(" ".repeat(width - used - tail_cells - 1)));
    spans.extend(tail);
    spans.push(Span::raw(" "));
    Line::from(spans)
}

fn draw_secrets(f: &mut Frame, app: &App, area: Rect) {
    let visible = app.visible_secrets();
    let title = match (&app.mode, app.filter.is_empty()) {
        (Mode::Filter, _) => format!(" Secrets  /{}▏ ", app.filter),
        (_, false) => format!(" Secrets  /{} ({}) ", app.filter, visible.len()),
        _ => format!(" Secrets ({}) ", visible.len()),
    };
    let items: Vec<ListItem> = visible
        .iter()
        .map(|s| ListItem::new(sanitize(&s.id)))
        .collect();
    let mut state = ListState::default();
    if !visible.is_empty() {
        state.select(Some(app.secret_sel));
    }
    let list = List::new(items)
        .block(pane_block(title, app.pane == Pane::Secrets))
        .highlight_style(highlight());
    f.render_stateful_widget(list, area, &mut state);
}

fn draw_versions(f: &mut Frame, app: &App, area: Rect) {
    let Some((secret, versions)) = app.versions() else {
        f.render_widget(
            Paragraph::new("press Enter on a secret to see its versions")
                .block(pane_block(" Versions ".into(), app.pane == Pane::Versions)),
            area,
        );
        return;
    };
    let rows: Vec<Row> = versions
        .iter()
        .map(|v| {
            let color = match v.state {
                VersionState::Enabled => Color::Green,
                VersionState::Disabled => Color::Yellow,
                VersionState::Destroyed => Color::Red,
                VersionState::Unknown => Color::Gray,
            };
            Row::new(vec![
                Cell::from(v.number.to_string()),
                Cell::from(format!("{} {}", state_icon(v.state), v.state.as_str()))
                    .style(Style::new().fg(color)),
                Cell::from(v.create_time.clone()),
            ])
        })
        .collect();
    let mut state = TableState::default();
    if !versions.is_empty() {
        state.select(Some(app.version_sel));
    }
    let table = Table::new(
        rows,
        [
            Constraint::Length(8),
            Constraint::Length(12),
            Constraint::Min(10),
        ],
    )
    .header(
        Row::new(vec!["VERSION", "STATE", "CREATED"])
            .style(Style::new().add_modifier(Modifier::BOLD)),
    )
    .block(pane_block(
        format!(" Versions of {} ", sanitize(secret)),
        app.pane == Pane::Versions,
    ))
    .row_highlight_style(highlight());
    f.render_stateful_widget(table, area, &mut state);
}

fn draw_value(f: &mut Frame, app: &App, area: Rect) {
    let (title, body) = match app.revealed() {
        Some(r) => {
            let text = match r.value.as_text() {
                Some(t) => sanitize(t),
                None => format!("<binary, {} bytes>", r.value.len()),
            };
            let hint = if r.value.as_text().is_some() {
                " · v full view"
            } else {
                ""
            };
            (
                format!(" Value of {} v{}{hint} ", sanitize(&r.secret), r.number),
                text,
            )
        }
        None => {
            let has = |k: &str| app.actions().iter().any(|(key, _)| *key == k);
            let hint = if has("r") {
                format!("{MASK}   r reveal · v full view · y copy")
            } else if has("Enter") {
                "press Enter to load the versions of this secret".to_string()
            } else {
                MASK.to_string()
            };
            (" Value ".to_string(), hint)
        }
    };
    f.render_widget(
        Paragraph::new(body)
            .wrap(Wrap { trim: false })
            .block(Block::bordered().title(title)),
        area,
    );
}

/// The footer, packed into as few lines of `width` as it takes without
/// splitting a key from what it does.
fn footer_lines(app: &App, width: usize) -> Vec<String> {
    let items: Vec<String> = match (&app.status, &app.mode) {
        (Some(s), _) => return vec![s.clone()],
        (None, Mode::Filter) => return vec!["type to filter · Enter apply · Esc clear".into()],
        _ => app
            .actions()
            .iter()
            .map(|(k, what)| format!("{k} {what}"))
            .collect(),
    };
    let mut lines: Vec<String> = Vec::new();
    for item in items {
        match lines.last_mut() {
            Some(l) if Line::from(format!("{l} · {item}")).width() <= width => {
                l.push_str(" · ");
                l.push_str(&item);
            }
            _ => lines.push(item),
        }
    }
    lines
}

fn draw_footer(f: &mut Frame, lines: Vec<String>, area: Rect) {
    let text: Vec<Line> = lines.into_iter().map(Line::from).collect();
    f.render_widget(
        Paragraph::new(text).style(Style::new().fg(Color::DarkGray)),
        area,
    );
}

fn draw_view(f: &mut Frame, app: &App, v: &ValueView, area: Rect) {
    let Some(r) = app.revealed() else {
        return;
    };
    let text = r.value.as_text().unwrap_or("");
    let (width, height) = view::inner_size(f.area().width, f.area().height);
    let rows = view::wrap_rows(text, width);
    let lines: Vec<Vec<char>> = text
        .lines()
        .map(|l| sanitize(l).chars().collect())
        .collect();
    let matches = view::find_matches(text, &v.query);
    let hit = Style::new().bg(Color::Yellow).fg(Color::Black);
    let current = Style::new()
        .bg(Color::LightRed)
        .fg(Color::Black)
        .add_modifier(Modifier::BOLD);

    let shown: Vec<Line> = rows
        .iter()
        .skip(v.scroll)
        .take(height)
        .map(|row| {
            let chars = &lines[row.line][row.start..row.end];
            let style_at = |i: usize| {
                let pos = row.start + i;
                match matches
                    .iter()
                    .position(|m| m.line == row.line && m.start <= pos && pos < m.end)
                {
                    Some(k) if k == v.current => current,
                    Some(_) => hit,
                    None => Style::new(),
                }
            };
            // Consecutive chars with the same style make one span
            let mut spans: Vec<Span> = Vec::new();
            let mut run = String::new();
            let mut run_style = Style::new();
            for (i, c) in chars.iter().enumerate() {
                let st = style_at(i);
                if st != run_style && !run.is_empty() {
                    spans.push(Span::styled(std::mem::take(&mut run), run_style));
                }
                run_style = st;
                run.push(*c);
            }
            if !run.is_empty() {
                spans.push(Span::styled(run, run_style));
            }
            Line::from(spans)
        })
        .collect();

    let first = if rows.is_empty() { 0 } else { v.scroll + 1 };
    let last = (v.scroll + height).min(rows.len());
    let title = format!(
        " Value of {} v{} · rows {first}–{last} of {} ",
        sanitize(&r.secret),
        r.number,
        rows.len()
    );
    f.render_widget(Paragraph::new(shown).block(pane_block(title, true)), area);
    if rows.len() > height {
        let mut state = ScrollbarState::new(rows.len().saturating_sub(height))
            .position(v.scroll)
            .viewport_content_length(height);
        f.render_stateful_widget(
            Scrollbar::new(ScrollbarOrientation::VerticalRight)
                .begin_symbol(None)
                .end_symbol(None),
            area,
            &mut state,
        );
    }
}

fn draw_view_footer(f: &mut Frame, app: &App, v: &ValueView, area: Rect) {
    let found = || match app.revealed().and_then(|r| r.value.as_text()) {
        Some(t) => view::find_matches(t, &v.query).len(),
        None => 0,
    };
    let text = if let Some(s) = &app.status {
        s.clone()
    } else if v.typing {
        let n = found();
        let count = match (v.query.is_empty(), n) {
            (true, _) => String::new(),
            (false, 0) => " · no matches".into(),
            (false, n) => format!(" · match {}/{n}", v.current + 1),
        };
        format!(
            "search: {}▏{count} · Enter keep · Esc cancel",
            sanitize(&v.query)
        )
    } else if !v.query.is_empty() {
        match found() {
            0 => format!(
                "/{}: no matches · / new search · Esc clear",
                sanitize(&v.query)
            ),
            n => format!(
                "/{}: match {}/{n} · n/N next/previous · / new search · Esc clear",
                sanitize(&v.query),
                v.current + 1
            ),
        }
    } else {
        "↑/↓ move · PgUp/PgDn page · Home/End top/bottom · / search · y copy · Esc close".into()
    };
    f.render_widget(
        Paragraph::new(text).style(Style::new().fg(Color::DarkGray)),
        area,
    );
}

fn draw_confirm(f: &mut Frame, app: &App, p: &PendingWrite) {
    let width = usize::from(popup_width(f.area()).saturating_sub(2)).max(1);
    let mut text: Vec<Line> = Vec::new();
    let title = match p {
        PendingWrite::Rotate {
            secret,
            to_disable,
            value,
            previous,
        } => {
            for l in [
                format!("Secret:   {}", sanitize(secret)),
                format!("Project:  {}", app.project),
                match to_disable {
                    0 => "No older versions to disable.".to_string(),
                    1 => "1 older version will be disabled.".to_string(),
                    n => format!("{n} older versions will be disabled."),
                },
            ] {
                text.extend(wrap(&l, width).into_iter().map(Line::from));
            }
            text.push(Line::from(""));
            // Borders, the blank line and the prompt take 4 rows; the header
            // is already in `text`. Every row is pre-wrapped, so the count is exact
            let used = text.len() + 4;
            let room = usize::from(f.area().height).saturating_sub(used).max(1);
            text.extend(diff_text(previous, value, width, room));
            " Publish a new version "
        }
        PendingWrite::Disable { secret, number } => {
            text.push(Line::from(format!("Secret:   {}", sanitize(secret))));
            text.push(Line::from(format!("Project:  {}", app.project)));
            text.push(Line::from(format!("Version:  {number}")));
            " Disable version "
        }
    };
    text.push(Line::from(""));
    text.push(Line::from(Span::styled(
        "y confirm · any other key cancels",
        Style::new().add_modifier(Modifier::BOLD),
    )));
    popup(f, title, text, Color::Yellow);
}

/// Unchanged lines kept on each side of a change.
const DIFF_CONTEXT: usize = 2;

/// The change from `previous` to `value` as at most `room` rows of `width`
/// columns: a summary, then each change with a little context, coloured.
/// Untouched parts of the secret stay off the screen.
fn diff_text(
    previous: &SecretValue,
    value: &SecretValue,
    width: usize,
    room: usize,
) -> Vec<Line<'static>> {
    let (Some(old), Some(new)) = (previous.as_text(), value.as_text()) else {
        return vec![Line::from(format!(
            "Value: {} → {} bytes (binary, no diff)",
            previous.len(),
            value.len()
        ))];
    };
    let lines = diff_lines(old, new);
    let removed = Style::new().fg(Color::Red);
    let added = Style::new().fg(Color::Green);
    let same = Style::new().fg(Color::DarkGray);
    let count = |want: fn(&DiffLine) -> bool| lines.iter().filter(|l| want(l)).count();
    let n_added = count(|l| matches!(l, DiffLine::Added(_)));
    let n_removed = count(|l| matches!(l, DiffLine::Removed(_)));

    let mut head = vec![Line::from(format!(
        "Changes: +{n_added} −{n_removed} lines"
    ))];
    if n_added + n_removed == 0 {
        head.push(Line::from(Span::styled(
            "(only the trailing newline changes)",
            same,
        )));
    }

    // Every row with the number of secret lines it stands for, so a cut can
    // say how many lines it hides
    let mut rows: Vec<(Line<'static>, usize)> = Vec::new();
    for shown in around_changes(&lines, DIFF_CONTEXT) {
        match shown {
            Shown::Skipped(n) => rows.push((
                Line::from(Span::styled(format!("  ⋯ {n} unchanged lines"), same)),
                n,
            )),
            Shown::Line(d) => {
                let (prefix, l, style) = match d {
                    DiffLine::Same(l) => ("  ", l, same),
                    DiffLine::Removed(l) => ("- ", l, removed),
                    DiffLine::Added(l) => ("+ ", l, added),
                };
                let body = width.saturating_sub(2).max(1);
                for (k, chunk) in wrap(&sanitize(l), body).into_iter().enumerate() {
                    let lead = if k == 0 { prefix } else { "  " };
                    rows.push((
                        Line::from(Span::styled(format!("{lead}{chunk}"), style)),
                        usize::from(k == 0),
                    ));
                }
            }
        }
    }

    let budget = room.saturating_sub(head.len());
    let mut out = head;
    if rows.len() <= budget {
        out.extend(rows.into_iter().map(|(l, _)| l));
    } else {
        let keep = budget.saturating_sub(1);
        let hidden: usize = rows[keep..].iter().map(|(_, n)| n).sum();
        out.extend(rows.into_iter().take(keep).map(|(l, _)| l));
        out.push(Line::from(Span::styled(
            format!("… {hidden} more lines (enlarge the terminal to see them)"),
            same,
        )));
    }
    out
}

/// `s` cut into rows of at most `width` display columns. Always one row at
/// least, so an empty line still takes its place.
fn wrap(s: &str, width: usize) -> Vec<String> {
    let mut out = Vec::new();
    let mut row = String::new();
    let mut used = 0;
    for c in s.chars() {
        let w = c.width().unwrap_or(0);
        if used + w > width && !row.is_empty() {
            out.push(std::mem::take(&mut row));
            used = 0;
        }
        row.push(c);
        used += w;
    }
    out.push(row);
    out
}

fn draw_notice(f: &mut Frame, msg: &str) {
    let mut text: Vec<Line> = msg.lines().map(|l| Line::from(sanitize(l))).collect();
    text.push(Line::from(""));
    text.push(Line::from(Span::styled(
        "press any key",
        Style::new().fg(Color::DarkGray),
    )));
    popup(f, " Notice ", text, Color::Cyan);
}

fn popup_width(area: Rect) -> u16 {
    area.width.saturating_sub(4).min(80)
}

fn popup(f: &mut Frame, title: &str, text: Vec<Line>, color: Color) {
    let area = f.area();
    let width = popup_width(area);
    let height = (u16::try_from(text.len()).unwrap_or(u16::MAX) + 2)
        .saturating_add(2)
        .min(area.height);
    let rect = Rect {
        x: area.x + (area.width.saturating_sub(width)) / 2,
        y: area.y + (area.height.saturating_sub(height)) / 2,
        width,
        height,
    };
    f.render_widget(Clear, rect);
    f.render_widget(
        Paragraph::new(text).wrap(Wrap { trim: false }).block(
            Block::bordered()
                .title(title.to_string())
                .border_style(Style::new().fg(color)),
        ),
        rect,
    );
}

/// Control characters would drive the terminal; show them as `�` instead.
fn sanitize(s: &str) -> String {
    s.chars()
        .map(|c| {
            if c.is_control() && c != '\n' {
                '\u{fffd}'
            } else {
                c
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gcp::secrets::{SecretMeta, VersionMeta, VersionState};
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;
    use std::collections::BTreeMap;
    use std::time::Instant;

    fn render(app: &App) -> String {
        let mut term = Terminal::new(TestBackend::new(100, 30)).unwrap();
        term.draw(|f| draw(f, app)).unwrap();
        let buf = term.backend().buffer();
        let mut out = String::new();
        for y in 0..buf.area.height {
            for x in 0..buf.area.width {
                out.push_str(buf[(x, y)].symbol());
            }
            out.push('\n');
        }
        out
    }

    fn key(c: char) -> KeyEvent {
        KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE)
    }

    fn app() -> App {
        let mut app = App::new("dev".into(), "my-project".into());
        app.set_secrets(vec![SecretMeta {
            id: "db-pass".into(),
            create_time: String::new(),
            labels: BTreeMap::new(),
        }]);
        app.set_versions(
            "db-pass",
            vec![
                VersionMeta {
                    number: 2,
                    state: VersionState::Enabled,
                    create_time: "2026-11-17T10:00:00Z".into(),
                },
                VersionMeta {
                    number: 1,
                    state: VersionState::Enabled,
                    create_time: "2026-11-16T10:00:00Z".into(),
                },
            ],
        );
        app
    }

    #[test]
    fn value_is_masked_until_revealed() {
        let mut app = app();
        let before = render(&app);
        assert!(!before.contains("hunter2"));
        assert!(before.contains("••••••••"));
        assert!(before.contains("dev") && before.contains("my-project"));
        app.on_key(key('r'));
        app.set_revealed(SecretValue::new(b"hunter2".to_vec()), Instant::now());
        assert!(render(&app).contains("hunter2"));
    }

    #[test]
    fn version_states_carry_an_icon() {
        let mut app = app();
        let mut v = app.versions().map(|(_, v)| v.to_vec()).unwrap_or_default();
        v[1].state = VersionState::Disabled;
        app.set_versions("db-pass", v);
        let screen = render(&app);
        assert!(screen.contains("● ENABLED"), "{screen}");
        assert!(screen.contains("○ DISABLED"), "{screen}");
    }

    #[test]
    fn binary_value_shows_a_placeholder() {
        let mut app = app();
        app.on_key(key('r'));
        app.set_revealed(SecretValue::new(vec![0xff, 0xfe]), Instant::now());
        assert!(render(&app).contains("<binary, 2 bytes>"));
    }

    #[test]
    fn confirm_dialog_names_secret_and_count() {
        let mut app = app();
        app.on_key(key('e'));
        app.edited(&SecretValue::new(b"a".to_vec()), b"b".to_vec());
        let screen = render(&app);
        assert!(screen.contains("db-pass"), "{screen}");
        assert!(screen.contains("my-project"), "{screen}");
        assert!(screen.contains("2 older versions"), "{screen}");
    }

    fn row_of(term: &Terminal<TestBackend>, needle: &str) -> Option<(u16, u16)> {
        let buf = term.backend().buffer();
        for y in 0..buf.area.height {
            let row: String = (0..buf.area.width).map(|x| buf[(x, y)].symbol()).collect();
            if let Some(byte) = row.find(needle) {
                let x = u16::try_from(row[..byte].chars().count()).unwrap();
                return Some((x, y));
            }
        }
        None
    }

    #[test]
    fn confirm_dialog_shows_a_coloured_diff() {
        let mut app = app();
        app.on_key(key('e'));
        app.edited(
            &SecretValue::new(b"user=a\npass=old".to_vec()),
            b"user=a\npass=new\n".to_vec(),
        );
        let mut term = Terminal::new(TestBackend::new(100, 30)).unwrap();
        term.draw(|f| draw(f, &app)).unwrap();
        let buf = term.backend().buffer().clone();
        let (x, y) = row_of(&term, "- pass=old").expect("removed line");
        assert_eq!(buf[(x, y)].fg, Color::Red);
        let (x, y) = row_of(&term, "+ pass=new").expect("added line");
        assert_eq!(buf[(x, y)].fg, Color::Green);
        assert!(row_of(&term, "  user=a").is_some(), "context line");
        assert!(row_of(&term, "y confirm").is_some());
    }

    #[test]
    fn long_diff_is_cut_and_keeps_the_prompt_visible() {
        let mut app = app();
        app.on_key(key('e'));
        let new: String = (0..100).map(|i| format!("line{i}\n")).collect();
        app.edited(&SecretValue::new(Vec::new()), new.into_bytes());
        let mut term = Terminal::new(TestBackend::new(100, 30)).unwrap();
        term.draw(|f| draw(f, &app)).unwrap();
        assert!(row_of(&term, "more lines").is_some());
        assert!(row_of(&term, "y confirm").is_some());
    }

    fn confirm_screen(old: &str, new: &str, w: u16, h: u16) -> Terminal<TestBackend> {
        let mut app = app();
        app.on_key(key('e'));
        app.edited(
            &SecretValue::new(old.as_bytes().to_vec()),
            new.as_bytes().to_vec(),
        );
        let mut term = Terminal::new(TestBackend::new(w, h)).unwrap();
        term.draw(|f| draw(f, &app)).unwrap();
        term
    }

    fn screen_text(term: &Terminal<TestBackend>) -> String {
        let buf = term.backend().buffer();
        (0..buf.area.height)
            .map(|y| {
                (0..buf.area.width)
                    .map(|x| buf[(x, y)].symbol())
                    .collect::<String>()
                    + "\n"
            })
            .collect()
    }

    #[test]
    fn a_change_deep_in_a_large_secret_is_shown_without_the_untouched_lines() {
        let old = numbered(200);
        let new = old.replace("L150\n", "CHANGED\n");
        let term = confirm_screen(&old, &new, 100, 30);
        let screen = screen_text(&term);
        assert!(row_of(&term, "- L150").is_some(), "{screen}");
        assert!(row_of(&term, "+ CHANGED").is_some(), "{screen}");
        // Only a little context around the change, not the top of the secret
        assert!(!screen.contains("L000"), "{screen}");
        assert!(!screen.contains("L140"), "{screen}");
        assert!(row_of(&term, "y confirm").is_some(), "{screen}");
    }

    #[test]
    fn long_lines_do_not_push_the_prompt_out() {
        let old: String = (0..20)
            .map(|i| format!("{i}{}\n", "x".repeat(300)))
            .collect();
        let new: String = (0..20)
            .map(|i| format!("{i}{}\n", "y".repeat(300)))
            .collect();
        let term = confirm_screen(&old, &new, 100, 30);
        let screen = screen_text(&term);
        assert!(row_of(&term, "y confirm").is_some(), "{screen}");
        assert!(row_of(&term, "more lines").is_some(), "{screen}");
    }

    #[test]
    fn a_single_long_json_line_keeps_the_prompt_visible() {
        let old = format!("{{\"key\":\"{}\"}}", "a".repeat(5000));
        let new = format!("{{\"key\":\"{}\"}}", "b".repeat(5000));
        let term = confirm_screen(&old, &new, 100, 30);
        let screen = screen_text(&term);
        assert!(row_of(&term, "y confirm").is_some(), "{screen}");
    }

    #[test]
    fn small_terminals_keep_the_prompt_visible() {
        let old = numbered(50);
        let new = numbered(50).replace("L010", "X").replace("L040", "Y");
        let term = confirm_screen(&old, &new, 60, 16);
        let screen = screen_text(&term);
        assert!(row_of(&term, "y confirm").is_some(), "{screen}");
    }

    #[test]
    fn control_characters_are_not_sent_to_the_terminal() {
        let mut app = app();
        app.on_key(key('r'));
        app.set_revealed(SecretValue::new(b"a\x1b[2Jb".to_vec()), Instant::now());
        assert!(!render(&app).contains('\x1b'));
    }

    fn in_view(value: &str) -> App {
        let mut app = app();
        app.set_viewport(100, 30);
        app.on_key(key('v'));
        app.set_revealed(SecretValue::new(value.as_bytes().to_vec()), Instant::now());
        app
    }

    fn numbered(n: usize) -> String {
        (0..n).map(|i| format!("L{i:03}\n")).collect()
    }

    #[test]
    fn view_is_full_screen_and_scrolls() {
        let mut app = in_view(&numbered(100));
        for _ in 0..5 {
            app.on_key(key('j'));
        }
        let screen = render(&app);
        // 30 rows minus header, footer and two borders leave 26: L005..=L030
        assert!(
            screen.contains("L005") && screen.contains("L030"),
            "{screen}"
        );
        assert!(
            !screen.contains("L004") && !screen.contains("L031"),
            "{screen}"
        );
        assert!(!screen.contains("Versions"), "panes are hidden: {screen}");
        assert!(screen.contains("rows 6–31 of 100"), "{screen}");
    }

    #[test]
    fn search_highlights_matches_and_counts_them() {
        let mut app = in_view("x key y\nnone\nanother Key\n");
        app.on_key(key('/'));
        for c in "key".chars() {
            app.on_key(key(c));
        }
        app.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        let mut term = Terminal::new(TestBackend::new(100, 30)).unwrap();
        term.draw(|f| draw(f, &app)).unwrap();
        let buf = term.backend().buffer().clone();
        let (x, y) = row_of(&term, "key y").unwrap();
        assert_eq!(buf[(x, y)].bg, Color::LightRed, "current match");
        let (x, y) = row_of(&term, "Key").unwrap();
        assert_eq!(buf[(x, y)].bg, Color::Yellow, "other match");
        assert_eq!(
            buf[(x - 1, y)].bg,
            Color::Reset,
            "text around a match is plain"
        );
        assert!(row_of(&term, "match 1/2").is_some());
    }

    #[test]
    fn search_without_matches_says_so() {
        let mut app = in_view("abc\n");
        app.on_key(key('/'));
        app.on_key(key('z'));
        assert!(render(&app).contains("no matches"));
    }

    #[test]
    fn value_panel_points_to_the_full_view() {
        let mut app = app();
        app.on_key(key('r'));
        app.set_revealed(SecretValue::new(b"hunter2".to_vec()), Instant::now());
        assert!(render(&app).contains("v full view"));
    }

    /// The last two screen lines, where a wrapped footer lands.
    fn footer(app: &App) -> String {
        let screen = render(app);
        let lines: Vec<&str> = screen.lines().collect();
        lines[lines.len() - 2..].join("\n")
    }

    #[test]
    fn footer_lists_only_what_works_now() {
        let mut fresh = App::new("dev".into(), "my-project".into());
        fresh.set_secrets(vec![SecretMeta {
            id: "db-pass".into(),
            create_time: String::new(),
            labels: BTreeMap::new(),
        }]);
        let f = footer(&fresh);
        assert!(f.contains("Enter versions"), "{f}");
        assert!(!f.contains("reveal") && !f.contains("copy"), "{f}");
        assert!(render(&fresh).contains("press Enter to load the versions"));

        let f = footer(&app());
        assert!(f.contains("r reveal") && f.contains("x disable"), "{f}");
    }

    #[test]
    fn view_footer_names_the_arrow_keys() {
        let app = in_view(&numbered(100));
        let f = footer(&app);
        assert!(f.contains("↑/↓") && f.contains("PgUp/PgDn"), "{f}");
        assert!(!f.contains("j/k"), "{f}");
    }

    #[test]
    fn a_long_footer_wraps_instead_of_losing_keys() {
        let mut app = app();
        app.on_key(key('r'));
        app.set_revealed(SecretValue::new(b"hunter2".to_vec()), Instant::now());
        let screen = render(&app);
        assert!(screen.contains("q quit"), "{screen}");
        assert!(screen.contains("x disable"), "{screen}");
    }

    fn notice() -> crate::update::Notice {
        crate::update::Notice {
            latest: "0.3.0".into(),
            command: "gsecret update".into(),
        }
    }

    fn header(app: &App, width: u16) -> (String, Terminal<TestBackend>) {
        let mut term = Terminal::new(TestBackend::new(width, 30)).unwrap();
        term.draw(|f| draw(f, app)).unwrap();
        let buf = term.backend().buffer();
        let line: String = (0..width)
            .map(|x| buf[(x, 0)].symbol().to_string())
            .collect();
        (line, term)
    }

    #[test]
    fn header_shows_update_notice() {
        let mut a = app();
        a.update = Some(notice());
        let (line, term) = header(&a, 100);
        assert!(
            line.trim_end()
                .ends_with("\u{2191} v0.3.0 \u{b7} gsecret update"),
            "{line:?}"
        );
        assert!(line.starts_with(" gsecret "), "{line:?}");
        let x = line.chars().position(|c| c == '\u{2191}').unwrap() as u16;
        assert_eq!(term.backend().buffer()[(x, 0)].fg, Color::Yellow);
        assert_eq!(
            line.chars().count() - line.trim_end().chars().count(),
            1,
            "one cell of margin"
        );
    }

    #[test]
    fn header_drops_command_when_narrow() {
        let mut a = app();
        a.update = Some(notice());
        let (line, _) = header(&a, 60);
        assert!(line.trim_end().ends_with("\u{2191} v0.3.0"), "{line:?}");
        assert!(!line.contains("gsecret update"), "{line:?}");
    }

    #[test]
    fn header_hides_notice_when_too_narrow() {
        let mut a = app();
        a.update = Some(notice());
        let (line, _) = header(&a, 45);
        assert!(!line.contains('\u{2191}'), "{line:?}");
        assert!(line.contains("account dev"), "{line:?}");
    }

    #[test]
    fn header_has_no_notice_without_update() {
        let (line, _) = header(&app(), 100);
        assert!(!line.contains('\u{2191}'), "{line:?}");
    }
}
