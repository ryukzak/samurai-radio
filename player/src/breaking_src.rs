//! The breaking panel (`b`, `B` or `W`, or the RUNDOWN's " b breaking "
//! button): its top line airs breaking news now (`b` again or Enter), the
//! rows below say where breaking news comes from: auto (the repo the user works in now) or one repo of config.toml
//! [[writer.repos]], pinned for a while or until changed. The writer owns it
//! (`radio-writer focus`, state/focus.json); this panel only runs that command.

use std::path::{Path, PathBuf};
use std::process::Command;

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, Clear, Paragraph, Wrap};
use serde_json::Value;

use crate::style::{BOLD, dim};

/// How long a pin lasts: the label and `--for` (None: until changed).
pub const DURATIONS: [(&str, Option<&str>); 5] = [
    ("until you change it", None),
    ("for 1 hour", Some("1h")),
    ("for 2 hours", Some("2h")),
    ("for 4 hours", Some("4h")),
    ("for today (12 h)", Some("12h")),
];

/// One choice in the panel.
#[derive(Clone, Debug, PartialEq)]
pub enum Choice {
    /// Follow the repo the user works in (drops a pin).
    Auto,
    /// Pin this repo: its name and a local folder of it (None: GitHub only, cannot be pinned).
    Repo { name: String, path: Option<String> },
}

#[derive(Clone, Debug, Default)]
pub struct Picker {
    pub choices: Vec<Choice>,
    /// The top line (air breaking news now) is picked, not a source row.
    pub action: bool,
    /// The source row picked (or that ↓ from the top line goes to).
    pub cursor: usize,
    pub duration: usize,
    /// `radio-writer focus --json` when the panel opened (or after a change).
    pub info: Option<Value>,
    /// What went wrong running the writer, if it did.
    pub error: Option<String>,
}

fn writer() -> Result<PathBuf, String> {
    crate::settings::locate("writer")
}

/// How long `radio-writer focus` may take.
const FOCUS_LIMIT: std::time::Duration = std::time::Duration::from_secs(3);

/// `radio-writer focus --json`.
pub fn focus_json(home: &Path) -> Result<Value, String> {
    let out = crate::jobs::output_within(
        Command::new(writer()?)
            .arg("focus")
            .arg("--json")
            .arg("--home")
            .arg(home),
        FOCUS_LIMIT,
    )
    .map_err(|e| format!("radio-writer focus: {e}"))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        return Err(err
            .lines()
            .last()
            .unwrap_or("radio-writer focus failed")
            .to_string());
    }
    serde_json::from_slice(&out.stdout).map_err(|e| format!("radio-writer focus --json: {e}"))
}

/// The short chip text: "samurai-radio (auto)", "sansara (pinned)", "none".
pub fn chip(info: &Value) -> String {
    match (info["repo"].as_str(), info["how"].as_str()) {
        (Some(r), Some(h)) => format!("{r} ({h})"),
        (Some(r), None) => r.to_string(),
        _ => "none now".into(),
    }
}

fn expand(p: &str) -> String {
    match p.strip_prefix("~/") {
        Some(rest) => std::env::var("HOME")
            .map(|h| format!("{h}/{rest}"))
            .unwrap_or_else(|_| p.to_string()),
        None => p.to_string(),
    }
}

impl Picker {
    /// The panel for these repos, with the writer's view of the focus now.
    pub fn open(repos: &[crate::config::Repo], home: &Path) -> Self {
        let mut choices = vec![Choice::Auto];
        for r in repos {
            let path = r.paths.iter().find(|p| !p.contains('*')).cloned();
            let name = r
                .github
                .as_deref()
                .and_then(|g| g.rsplit('/').next())
                .map(str::to_string)
                .or_else(|| {
                    path.as_deref()
                        .and_then(|p| p.trim_end_matches('/').rsplit('/').next())
                        .map(str::to_string)
                })
                .unwrap_or_else(|| "?".into());
            choices.push(Choice::Repo { name, path });
        }
        let (info, error) = match focus_json(home) {
            Ok(v) => (Some(v), None),
            Err(e) => (None, Some(e)),
        };
        // Start on what is in force: auto, or the pinned repo.
        let cursor = info
            .as_ref()
            .filter(|i| i["how"].as_str() == Some("pinned"))
            .and_then(|i| i["repo"].as_str())
            .and_then(|r| {
                choices
                    .iter()
                    .position(|c| matches!(c, Choice::Repo { name, .. } if name == r))
            })
            .unwrap_or(0);
        Self {
            choices,
            action: true,
            cursor,
            duration: 0,
            info,
            error,
        }
    }

    /// Runs the writer for the picked choice; the new focus, or why not.
    pub fn apply(&mut self, home: &Path) -> Result<String, String> {
        if let Choice::Repo { name, path: None } = &self.choices[self.cursor] {
            return Err(format!(
                "{name} has no local clone in config.toml (paths): only a folder can be pinned"
            ));
        }
        let mut cmd = Command::new(writer()?);
        cmd.arg("focus").arg("--home").arg(home);
        match &self.choices[self.cursor] {
            Choice::Auto | Choice::Repo { path: None, .. } => {
                cmd.arg("--clear");
            }
            Choice::Repo { path: Some(p), .. } => {
                cmd.arg(expand(p));
                if let Some(d) = DURATIONS[self.duration].1 {
                    cmd.arg("--for").arg(d);
                }
            }
        }
        let out = crate::jobs::output_within(&mut cmd, FOCUS_LIMIT)
            .map_err(|e| format!("radio-writer focus: {e}"))?;
        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stderr);
            return Err(err
                .lines()
                .last()
                .unwrap_or("radio-writer focus failed")
                .to_string());
        }
        let v = focus_json(home)?;
        let line = v["line"].as_str().unwrap_or("").to_string();
        self.info = Some(v);
        Ok(line)
    }

    /// ↑: the source row above, from the first one the top line.
    pub fn up(&mut self) {
        if self.cursor == 0 {
            self.action = true;
        } else if !self.action {
            self.cursor -= 1;
        }
    }

    /// ↓: from the top line to the source in force (where the panel
    /// opened it), else the row below.
    pub fn down(&mut self) {
        if self.action {
            self.action = self.choices.is_empty();
        } else {
            self.cursor = (self.cursor + 1).min(self.choices.len().saturating_sub(1));
        }
    }

    /// A click on row `row` (None: the top line).
    pub fn pick(&mut self, row: Option<usize>) {
        match row {
            Some(i) if i < self.choices.len() => {
                self.action = false;
                self.cursor = i;
            }
            _ => self.action = true,
        }
    }

    /// The top line: "⏎ / b  air breaking news now · from samurai-radio (auto), last 30 min".
    pub fn action_line(&self) -> String {
        let from = self.info.as_ref().map(chip).unwrap_or_else(|| "…".into());
        format!(
            "⏎ / b  air breaking news now · from {from}, last {} min",
            self.window()
        )
    }

    /// The auto window (minutes of git activity).
    fn window(&self) -> u64 {
        self.info
            .as_ref()
            .and_then(|i| i["window_minutes"].as_u64())
            .unwrap_or(30)
    }

    /// ←/→: how long a pin lasts.
    pub fn longer(&mut self, by: i32) {
        let n = DURATIONS.len() as i32;
        self.duration = (self.duration as i32 + by).rem_euclid(n) as usize;
    }
}

/// The panel over `area`.
pub fn draw(frame: &mut Frame, p: &Picker, area: Rect) {
    frame.render_widget(Clear, area);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Thick)
        .border_style(Style::default().fg(Color::Yellow))
        .title(Span::styled(
            " BREAKING NEWS ",
            Style::default().fg(Color::Red).add_modifier(BOLD),
        ));
    let inner = block.inner(area);
    frame.render_widget(block, area);
    // Clicks on the panel stay in it (its lines say what they do).
    crate::mouse::add(area, crate::mouse::Target::Pane(crate::mouse::Pane::Dialog));
    let mut out: Vec<Line> = vec![];
    // The top line: the action (row 0).
    let picked = p.action;
    let action = if picked {
        Style::default()
            .fg(Color::Black)
            .bg(Color::Red)
            .add_modifier(BOLD)
    } else {
        Style::default().fg(Color::Red).add_modifier(BOLD)
    };
    out.push(Line::from(vec![
        Span::styled(if picked { "▸ " } else { "  " }, action),
        Span::styled(p.action_line(), action),
    ]));
    let mut hits: Vec<(usize, Option<usize>)> = vec![(0, None)];
    out.push(Line::default());
    out.push(Line::from(Span::styled(
        "Where breaking news comes from",
        Style::default().fg(Color::Yellow).add_modifier(BOLD),
    )));
    match (&p.info, &p.error) {
        (Some(i), _) => {
            out.push(Line::from(vec![
                Span::styled("Now  ", Style::default().fg(Color::Yellow)),
                Span::styled(
                    i["line"].as_str().unwrap_or("").to_string(),
                    Style::default().add_modifier(BOLD),
                ),
            ]));
            if let Some(why) = i["why"].as_str() {
                out.push(Line::from(Span::styled(format!("     {why}"), dim())));
            }
        }
        (None, Some(e)) => out.push(Line::from(Span::styled(
            format!("the writer did not answer: {e}"),
            Style::default().fg(Color::Red),
        ))),
        _ => {}
    }
    out.push(Line::default());
    out.push(Line::from(Span::styled(
        "Only this source breaks in; every repo still feeds the regular news.",
        dim(),
    )));
    out.push(Line::default());
    let window = p.window();
    for (i, c) in p.choices.iter().enumerate() {
        let picked = !p.action && i == p.cursor;
        hits.push((out.len(), Some(i)));
        let base = if picked {
            Style::default().add_modifier(Modifier::REVERSED)
        } else {
            Style::default()
        };
        let (label, note) = match c {
            Choice::Auto => (
                "Auto: the repo you work in".to_string(),
                format!("the one with git activity in the last {window} min"),
            ),
            Choice::Repo {
                name,
                path: Some(p),
            } => (name.clone(), p.clone()),
            Choice::Repo { name, path: None } => {
                (name.clone(), "GitHub only: no local folder to pin".into())
            }
        };
        out.push(Line::from(vec![
            Span::styled(if picked { "▸ " } else { "  " }, base),
            Span::styled(format!("{label:<30}"), base.add_modifier(BOLD)),
            Span::styled(format!(" {note}"), if picked { base } else { dim() }),
        ]));
    }
    out.push(Line::default());
    if !p.action && matches!(p.choices.get(p.cursor), Some(Choice::Repo { .. })) {
        out.push(Line::from(vec![
            Span::styled("Pin  ", Style::default().fg(Color::Yellow)),
            Span::styled(
                format!("◂ {} ▸", DURATIONS[p.duration].0),
                Style::default().add_modifier(BOLD),
            ),
        ]));
        out.push(Line::default());
    }
    out.push(Line::from(Span::styled(
        if p.action {
            "b or Enter air it now · ↓ the source · Esc close"
        } else {
            "↑/↓ choose · ←/→ how long · Enter use it · b air now · Esc close"
        },
        dim(),
    )));
    // Each row's screen line: the lines above it, wrapped to the width.
    let width = inner.width.max(1) as usize;
    let top = |n: usize| -> usize {
        out[..n]
            .iter()
            .map(|l| l.width().max(1).div_ceil(width))
            .sum()
    };
    for (line, row) in hits {
        let y = top(line);
        if y < inner.height as usize {
            let r = Rect {
                y: inner.y + y as u16,
                height: 1,
                ..inner
            };
            crate::mouse::add(r, crate::mouse::Target::BreakingRow(row));
        }
    }
    frame.render_widget(Paragraph::new(out).wrap(Wrap { trim: false }), inner);
}
