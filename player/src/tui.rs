//! The terminal UI: what is on, how far along, and space / q.

use std::sync::mpsc::Receiver;
use std::time::Duration;

use anyhow::Result;
use ratatui::Frame;
use ratatui::crossterm::event::{self, Event as TermEvent, KeyCode, KeyEventKind, KeyModifiers};
use ratatui::layout::{Alignment, Constraint, Layout};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, Gauge, Paragraph};

use crate::mpv::{End, Event, Player};

#[derive(Clone, Debug, PartialEq)]
pub enum State {
    Loading,
    Playing,
    Paused,
    Buffering,
    Ended,
    Error(String),
}

impl State {
    fn label(&self) -> String {
        match self {
            State::Loading => "LOADING".into(),
            State::Playing => "PLAYING".into(),
            State::Paused => "PAUSED".into(),
            State::Buffering => "BUFFERING".into(),
            State::Ended => "ENDED".into(),
            State::Error(e) => format!("ERROR: {e}"),
        }
    }
    fn color(&self) -> Color {
        match self {
            State::Loading | State::Buffering => Color::Yellow,
            State::Playing => Color::Green,
            State::Paused => Color::Cyan,
            State::Ended => Color::Gray,
            State::Error(_) => Color::Red,
        }
    }
}

/// What the screen shows; changed only by player events.
#[derive(Clone, Debug)]
pub struct App {
    /// "Episode 80: Nicolas Tilly".
    pub now_playing: String,
    /// Where the list came from ("feed: cached 2h ago").
    pub source: String,
    pub state: State,
    pub position: f64,
    pub duration: Option<f64>,
    pub paused: bool,
    buffering: bool,
    loaded: bool,
    /// The last error mpv logged, shown under the bar.
    pub last_error: Option<String>,
}

impl App {
    pub fn new(now_playing: String, source: String, duration_hint: Option<f64>) -> Self {
        Self {
            now_playing,
            source,
            state: State::Loading,
            position: 0.,
            duration: duration_hint,
            paused: false,
            buffering: false,
            loaded: false,
            last_error: None,
        }
    }

    fn settled(&self) -> State {
        if self.buffering {
            State::Buffering
        } else if self.paused {
            State::Paused
        } else {
            State::Playing
        }
    }

    pub fn apply(&mut self, event: &Event) {
        match event {
            Event::Loading => {
                self.loaded = false;
                self.position = 0.;
                self.state = State::Loading;
            }
            Event::Playing => {
                self.loaded = true;
                self.state = self.settled();
            }
            Event::Paused(p) => {
                self.paused = *p;
                if self.loaded {
                    self.state = self.settled();
                }
            }
            Event::Buffering(b) => {
                self.buffering = *b;
                if self.loaded {
                    self.state = self.settled();
                }
            }
            Event::Position(s) => self.position = *s,
            Event::Duration(d) => self.duration = Some(*d),
            Event::Ended(End::Finished) => {
                self.loaded = false;
                self.state = State::Ended;
            }
            Event::Ended(End::Stopped) => {
                self.loaded = false;
                self.state = State::Ended;
            }
            Event::Ended(End::Failed(why)) => {
                self.loaded = false;
                let why = self.last_error.clone().unwrap_or_else(|| why.clone());
                self.state = State::Error(why);
            }
            Event::Error(message) => self.last_error = Some(message.clone()),
            Event::Exited(words) => {
                self.loaded = false;
                self.state = State::Error(format!(
                    "mpv exited{}",
                    words
                        .as_deref()
                        .map(|w| format!(": {w}"))
                        .unwrap_or_default()
                ));
            }
        }
    }

    fn ratio(&self) -> f64 {
        match self.duration {
            Some(d) if d > 0. => (self.position / d).clamp(0., 1.),
            _ => 0.,
        }
    }
}

/// "1:04:07" / "4:05".
pub fn clock(seconds: f64) -> String {
    let s = seconds.max(0.).floor() as u64;
    let (h, m, s) = (s / 3600, s / 60 % 60, s % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

pub fn draw(frame: &mut Frame, app: &App) {
    let outer = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Double)
        .border_style(Style::default().fg(Color::Red));
    let area = outer.inner(frame.area());
    frame.render_widget(outer, frame.area());

    let [header, _, now, _, bar, state, error, _, help] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(2),
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Min(0),
        Constraint::Length(1),
    ])
    .horizontal_margin(2)
    .areas(area);

    frame.render_widget(
        Paragraph::new(Line::from(Span::styled(
            "SAMURAI RADIO",
            Style::default().fg(Color::Red).add_modifier(Modifier::BOLD),
        )))
        .alignment(Alignment::Center),
        header,
    );
    frame.render_widget(
        Paragraph::new(vec![
            Line::from(Span::styled(
                "NOW PLAYING · music for programming",
                Style::default().fg(Color::DarkGray),
            )),
            Line::from(Span::styled(
                app.now_playing.clone(),
                Style::default().add_modifier(Modifier::BOLD),
            )),
        ]),
        now,
    );
    let total = app.duration.map(clock).unwrap_or_else(|| "--:--".into());
    frame.render_widget(
        Gauge::default()
            .gauge_style(Style::default().fg(Color::Red).bg(Color::Black))
            .ratio(app.ratio())
            .label(format!("{} / {}", clock(app.position), total)),
        bar,
    );
    frame.render_widget(
        Paragraph::new(Line::from(vec![
            Span::raw("state: "),
            Span::styled(
                app.state.label(),
                Style::default()
                    .fg(app.state.color())
                    .add_modifier(Modifier::BOLD),
            ),
        ])),
        state,
    );
    if let Some(e) = &app.last_error {
        frame.render_widget(
            Paragraph::new(Span::styled(
                format!("mpv: {e}"),
                Style::default().fg(Color::Red),
            )),
            error,
        );
    }
    frame.render_widget(
        Paragraph::new(Line::from(vec![
            Span::styled("space", Style::default().add_modifier(Modifier::BOLD)),
            Span::raw(" play/pause   "),
            Span::styled("q", Style::default().add_modifier(Modifier::BOLD)),
            Span::raw(" quit   "),
            Span::styled(app.source.clone(), Style::default().fg(Color::DarkGray)),
        ])),
        help,
    );
}

/// Runs the UI until q. `ratatui::init` puts the terminal back on panic;
/// the terminal is also restored on every return path here.
pub fn run(player: &Player, events: &Receiver<Event>, url: &str, mut app: App) -> Result<()> {
    player.play(url)?;
    let mut terminal = ratatui::init();
    let result = (|| -> Result<()> {
        loop {
            while let Ok(event) = events.try_recv() {
                app.apply(&event);
            }
            terminal.draw(|f| draw(f, &app))?;
            if !event::poll(Duration::from_millis(200))? {
                continue;
            }
            let TermEvent::Key(key) = event::read()? else {
                continue;
            };
            if key.kind != KeyEventKind::Press {
                continue;
            }
            match key.code {
                KeyCode::Char('q') | KeyCode::Char('Q') | KeyCode::Esc => return Ok(()),
                KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                    return Ok(());
                }
                KeyCode::Char(' ') => match app.state {
                    // Ended or failed: start the episode again.
                    State::Ended | State::Error(_) => {
                        app.last_error = None;
                        player.play(url)?;
                    }
                    _ => player.set_paused(!app.paused)?,
                },
                _ => {}
            }
        }
    })();
    ratatui::restore();
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    fn app() -> App {
        App::new(
            "Episode 80: Nicolas Tilly".into(),
            "feed: fetched now".into(),
            Some(3847.),
        )
    }

    #[test]
    fn states_follow_events() {
        let mut a = app();
        assert_eq!(a.state, State::Loading);
        a.apply(&Event::Paused(false));
        assert_eq!(a.state, State::Loading, "not loaded yet");
        a.apply(&Event::Playing);
        assert_eq!(a.state, State::Playing);
        a.apply(&Event::Position(12.3));
        a.apply(&Event::Paused(true));
        assert_eq!(a.state, State::Paused);
        a.apply(&Event::Paused(false));
        a.apply(&Event::Buffering(true));
        assert_eq!(a.state, State::Buffering);
        a.apply(&Event::Buffering(false));
        assert_eq!(a.state, State::Playing);
        a.apply(&Event::Error("Failed to open x".into()));
        a.apply(&Event::Ended(End::Failed("loading failed".into())));
        assert_eq!(a.state, State::Error("Failed to open x".into()));
        a.apply(&Event::Loading);
        assert_eq!(a.state, State::Loading);
        assert_eq!(a.position, 0.);
        a.apply(&Event::Ended(End::Finished));
        assert_eq!(a.state, State::Ended);
        a.apply(&Event::Exited(Some("bye".into())));
        assert_eq!(a.state, State::Error("mpv exited: bye".into()));
    }

    #[test]
    fn clocks() {
        assert_eq!(clock(0.), "0:00");
        assert_eq!(clock(65.9), "1:05");
        assert_eq!(clock(3847.), "1:04:07");
        assert_eq!(clock(-3.), "0:00");
    }

    #[test]
    fn the_screen_shows_header_episode_progress_and_state() {
        let mut a = app();
        a.apply(&Event::Playing);
        a.apply(&Event::Duration(3847.2));
        a.apply(&Event::Position(754.));
        let mut terminal = Terminal::new(TestBackend::new(70, 14)).unwrap();
        terminal.draw(|f| draw(f, &a)).unwrap();
        let screen: String = terminal
            .backend()
            .buffer()
            .content()
            .iter()
            .map(|c| c.symbol())
            .collect::<Vec<_>>()
            .chunks(70)
            .map(|row| row.concat() + "\n")
            .collect();
        for expected in [
            "SAMURAI RADIO",
            "Episode 80: Nicolas Tilly",
            "12:34 / 1:04:07",
            "state: PLAYING",
            "space play/pause",
            "q quit",
        ] {
            assert!(
                screen.contains(expected),
                "missing {expected:?} in\n{screen}"
            );
        }
    }
}
