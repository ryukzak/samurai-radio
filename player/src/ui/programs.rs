//! The PROGRAM row's keys (the top of the day view's RUNDOWN; its DETAIL
//! is the form in program_form.rs). `p` picks the row with the keys in its
//! form; ⏎ on the row enters it too. ↑/↓ choose a field (Ends, News, Host,
//! [apply], [cancel], then each program, then the picked one's Starts,
//! Length, [start]), ←/→ change the PENDING end (an hour on / back), news
//! (as planned, every 15, 30, 60 min, none) or host (each speaker of the
//! cast); nothing is written until ⏎ (or a click) on [apply]; [cancel] /
//! esc drops them. Starts (now, or later today by 15 min) and Length (1 h
//! to 12 h by 30 min; its own by default) are pending too. On a program,
//! Starts, Length or [start]: ⏎ starts it so (a second ⏎ confirms a switch
//! when one is on air, or started for later), S makes it start by
//! itself at its start on its days, H moves its hosts mode on (both in
//! config.toml); x stops the program on air (or calls off a later one).
//! And the meeting keys: E ends the meeting now, > extends it by 5
//! minutes, C cancels its silence.

use super::*;
use crate::program_form::{self, Field, Hit, ROW};
use crate::slots::program;
use crate::slots::rest::{self, NEWS_STEPS};

impl Ui {
    /// The PROGRAM row is the picked RUNDOWN row.
    fn program_picked(&self) -> bool {
        self.studio.row_pick.as_deref() == Some(ROW)
    }

    /// `p`: picks the PROGRAM row, the keys in its form.
    pub(super) fn pick_program_row(&mut self) -> Vec<Out> {
        let utc = self.clock.utc();
        let Some(desk) = self.station.slots.as_ref() else {
            self.station.say("the program clock is off (RADIO_SLOTS=0)");
            return vec![];
        };
        let on = desk
            .program_on_air(utc)
            .or_else(|| desk.program_pending(utc))
            .map(|p| p.name.clone());
        let pick = desk
            .programs
            .all()
            .iter()
            .position(|p| Some(p.name()) == on.as_deref())
            .unwrap_or(0);
        let was = self.program_picked();
        self.studio.row_pick = Some(ROW.into());
        self.studio.slot_pick = None;
        self.studio.detail_scroll = 0;
        self.studio.timeline_follow = true;
        self.studio.focus = Focus::Timeline;
        let f = &mut self.studio.program_form;
        if !was {
            f.drop_pending();
            f.said = None;
            f.pick = pick;
        }
        f.cursor = program_form::fields(desk, utc, f.pick).first().copied();
        vec![]
    }

    /// Another row was picked: the form forgets its pending values.
    pub(super) fn leave_program_row(&mut self) {
        let f = &mut self.studio.program_form;
        f.cursor = None;
        f.drop_pending();
        f.said = None;
    }

    /// A key on the day view; None: not the form's (the day keys go on).
    pub(super) fn program_form_key(&mut self, code: KeyCode) -> Option<Vec<Out>> {
        if !self.program_picked() {
            let f = &self.studio.program_form;
            if f.cursor.is_some() || !f.change.is_empty() || f.confirm.is_some() {
                self.leave_program_row();
            }
            return None;
        }
        let utc = self.clock.utc();
        let pick = self.studio.program_form.pick;
        let fields = program_form::fields(self.station.slots.as_ref()?, utc, pick);
        let Some(at) = self.studio.program_form.cursor else {
            if code != KeyCode::Enter {
                return None;
            }
            self.studio.program_form.cursor = fields.first().copied();
            return Some(vec![]);
        };
        // The fields change when a program starts or stops.
        let i = fields.iter().position(|f| *f == at);
        let at = match i {
            Some(_) => at,
            None => *fields.first()?,
        };
        let i = i.unwrap_or(0);
        let to = |f: Field, me: &mut Self| {
            me.studio.program_form.cursor = Some(f);
            if let Field::Program(p) = f {
                me.studio.program_form.pick(p);
            }
        };
        Some(match code {
            KeyCode::Up => {
                to(fields[i.saturating_sub(1)], self);
                vec![]
            }
            KeyCode::Down => {
                to(fields[(i + 1).min(fields.len() - 1)], self);
                vec![]
            }
            KeyCode::Left | KeyCode::Right => {
                let more = code == KeyCode::Right;
                match at {
                    Field::Ends | Field::News | Field::Host => self.form_step(at, more),
                    Field::Starts | Field::Length => self.plan_step(at, more),
                    Field::Go => vec![],
                    Field::Apply | Field::Cancel => {
                        to(if more { Field::Cancel } else { Field::Apply }, self);
                        vec![]
                    }
                    Field::Program(_) => vec![],
                }
            }
            KeyCode::Enter => match at {
                Field::Cancel => self.form_cancel(),
                Field::Program(p) => {
                    self.studio.program_form.pick(p);
                    self.form_start()
                }
                Field::Starts | Field::Length | Field::Go => self.form_start(),
                _ => self.form_apply(),
            },
            KeyCode::Esc => {
                let outs = self.form_cancel();
                self.studio.program_form.cursor = None;
                outs
            }
            KeyCode::Char('S') if matches!(at, Field::Program(_)) => self.form_schedule(),
            KeyCode::Char('H') if matches!(at, Field::Program(_)) => self.form_hosts(),
            KeyCode::Char('x') => self.form_stop(),
            _ => return None,
        })
    }

    /// A click in the form.
    pub(super) fn form_hit(&mut self, h: Hit) -> Vec<Out> {
        if !self.program_picked() {
            self.pick_program_row();
        }
        let f = &mut self.studio.program_form;
        match h {
            Hit::Pick(field) => {
                f.cursor = Some(field);
                if let Field::Program(p) = field {
                    f.pick(p);
                }
                vec![]
            }
            Hit::Step(field @ (Field::Starts | Field::Length), more) => {
                f.cursor = Some(field);
                self.plan_step(field, more)
            }
            Hit::Step(field, more) => {
                f.cursor = Some(field);
                self.form_step(field, more)
            }
            Hit::Apply => {
                f.cursor = Some(Field::Apply);
                self.form_apply()
            }
            Hit::Cancel => {
                f.cursor = Some(Field::Cancel);
                self.form_cancel()
            }
            Hit::Start => self.form_start(),
            Hit::Stop => self.form_stop(),
        }
    }

    /// ◀ ▶ on a field: its pending value moves (nothing is written).
    fn form_step(&mut self, field: Field, more: bool) -> Vec<Out> {
        let utc = self.clock.utc();
        let Some(desk) = self.station.slots.as_ref() else {
            return vec![];
        };
        let Some(p) = desk.program_on_air(utc).cloned() else {
            self.studio.program_form.said = Some("no program on air".into());
            return vec![];
        };
        let form = &self.studio.program_form;
        let mut change = form.pending(desk, utc);
        let done: Result<(), String> = match field {
            Field::Ends => {
                let from = change.ends.unwrap_or(p.ends_at);
                let hours = if more { 1 } else { -1 };
                rest::step_end(&p.name, p.started_at, from, hours, utc).map(|to| {
                    change.ends = (to != p.ends_at).then_some(to);
                })
            }
            Field::News => {
                let now = change.news_every.unwrap_or(p.news_every);
                let n = NEWS_STEPS.len();
                let i = NEWS_STEPS.iter().position(|x| *x == now).unwrap_or(0);
                let to = NEWS_STEPS[if more { (i + 1) % n } else { (i + n - 1) % n }];
                change.news_every = (to != p.news_every).then_some(to);
                Ok(())
            }
            Field::Host => {
                // Each speaker, then random (the writer's draw).
                let ids = program_form::host_choices(desk);
                let single = program_form::host_choice(desk, utc);
                if ids.len() < 2 {
                    Err("only one speaker in the cast: nobody else to read".into())
                } else {
                    let n = ids.len();
                    let now = change.host.clone().or(single.clone());
                    let j = match (now.and_then(|h| ids.iter().position(|x| *x == h)), more) {
                        (Some(i), true) => (i + 1) % n,
                        (Some(i), false) => (i + n - 1) % n,
                        (None, true) => 0,
                        (None, false) => n - 1,
                    };
                    let to = ids[j].clone();
                    change.host = (Some(&to) != single.as_ref()).then_some(to);
                    Ok(())
                }
            }
            _ => Ok(()),
        };
        let f = &mut self.studio.program_form;
        f.confirm = None;
        match done {
            Ok(()) => {
                f.change = change;
                f.of = Some((p.name.clone(), p.started_at));
                f.said = None;
            }
            Err(e) => f.said = Some(e),
        }
        vec![]
    }

    /// ◀ ▶ on Starts / Length: the picked program's pending start (now,
    /// or later today by 15 min) or length (1 h to 12 h by 30 min).
    fn plan_step(&mut self, field: Field, more: bool) -> Vec<Out> {
        let utc = self.clock.utc();
        let Some(desk) = self.station.slots.as_ref() else {
            return vec![];
        };
        let f = &self.studio.program_form;
        let Some(p) = program_form::to_start(desk, f.pick, utc) else {
            return vec![];
        };
        let mut plan = f.plan.clone();
        let done = match field {
            Field::Starts => program_form::step_start(plan.at, more, utc).map(|at| plan.at = at),
            _ => program_form::step_length(plan.length(p, utc), more).map(|m| {
                plan.minutes = Some(m);
            }),
        };
        let f = &mut self.studio.program_form;
        f.confirm = None;
        match done {
            Ok(()) => {
                f.plan = plan;
                f.said = None;
            }
            Err(e) => f.said = Some(e),
        }
        vec![]
    }

    /// [apply]: the pending values go into the day file; the LOG says
    /// what changed.
    fn form_apply(&mut self) -> Vec<Out> {
        let utc = self.clock.utc();
        let Some(desk) = self.station.slots.as_mut() else {
            return vec![];
        };
        let change = self.studio.program_form.pending(desk, utc);
        if change.is_empty() {
            self.studio.program_form.said =
                Some("nothing to apply: ◀ ▶ change the end, the news or the host".into());
            return vec![];
        }
        let name = desk
            .program_on_air(utc)
            .map(|p| p.name.clone())
            .unwrap_or_default();
        let what = desk.change_text(&change, utc);
        let host = change
            .host
            .as_deref()
            .map(|h| desk.cast.call(h).to_string());
        let line = match desk.apply_rest(&change, utc) {
            Ok(o) => {
                self.studio.program_form.drop_pending();
                format!("{name}: {what}: {}", o.text(host.as_deref()))
            }
            Err(e) => e,
        };
        self.station.say(line.clone());
        self.studio.program_form.said = Some(line);
        self.station.slots_soon();
        vec![]
    }

    /// [cancel] / esc: the pending values go.
    fn form_cancel(&mut self) -> Vec<Out> {
        let f = &mut self.studio.program_form;
        let had = !f.change.is_empty();
        f.drop_pending();
        f.said = had.then(|| "changes dropped".to_string());
        vec![]
    }

    /// The picked program's name.
    fn form_picked(&self) -> Option<String> {
        let desk = self.station.slots.as_ref()?;
        let all = desk.programs.all();
        all.get(self.studio.program_form.pick)
            .map(|p| p.name().to_string())
    }

    /// ⏎ on a program / [start]: starts it at its Starts for its Length
    /// (by default now, for its own); when one is on air (or started for
    /// later), the first asks, the second switches.
    fn form_start(&mut self) -> Vec<Out> {
        let utc = self.clock.utc();
        let Some(name) = self.form_picked() else {
            return vec![];
        };
        let Some(desk) = self.station.slots.as_ref() else {
            return vec![];
        };
        let on = desk
            .program_on_air(utc)
            .or_else(|| desk.program_pending(utc))
            .map(|p| p.name.clone());
        let f = &self.studio.program_form;
        // The on-air program itself restarts now for its own length.
        let (starts, ends) = match program_form::to_start(desk, f.pick, utc) {
            Some(p) => (f.plan.starts(utc), f.plan.ends_override(p, utc)),
            None => (utc, None),
        };
        let f = &mut self.studio.program_form;
        if on.is_some() && f.confirm.as_deref() != Some(name.as_str()) {
            f.confirm = Some(name);
            return vec![];
        }
        let outs = self.station.start_program_at(&name, starts, ends, utc);
        let date = crate::slots::local_date(utc);
        let mut said = None;
        if let Some(p) = self
            .station
            .slots
            .as_ref()
            .and_then(|d| d.programs.find(&name))
            && !p.runs_on(date)
        {
            let text = format!("{name} does not usually run today; started anyway");
            self.station.say(text.clone());
            said = Some(text);
        }
        let pick = self.studio.program_form.pick;
        let first = self
            .station
            .slots
            .as_ref()
            .and_then(|d| program_form::fields(d, utc, pick).first().copied());
        let later = starts > utc;
        if later
            && let Some(n) = self
                .station
                .slots
                .as_ref()
                .and_then(|d| d.program_pending(utc))
        {
            let text = format!(
                "{} starts at {}, until {} · x calls it off",
                n.name,
                program::hm(n.started_at),
                program::hm(n.ends_at)
            );
            said = Some(match said {
                Some(s) => format!("{s} · {text}"),
                None => text,
            });
        }
        let f = &mut self.studio.program_form;
        f.drop_pending();
        f.said = said;
        if f.cursor.is_some() {
            // Started for later: the keys stay on it (x calls it off).
            f.cursor = if later {
                Some(Field::Program(pick))
            } else {
                first
            };
        }
        self.station.slots_soon();
        outs
    }

    /// x / [stop]: the program on air stops.
    fn form_stop(&mut self) -> Vec<Out> {
        let utc = self.clock.utc();
        let f = &mut self.studio.program_form;
        f.drop_pending();
        f.said = None;
        if f.cursor.is_some() {
            f.cursor = Some(Field::Program(f.pick));
        }
        self.station.stop_program(utc)
    }

    /// S on a program: it starts by itself at its start on its days.
    fn form_schedule(&mut self) -> Vec<Out> {
        let Some(name) = self.form_picked() else {
            return vec![];
        };
        let Some(desk) = self.station.slots.as_mut() else {
            return vec![];
        };
        let said = desk.schedule_program(&name).unwrap_or_else(|e| e);
        self.station.say(said.clone());
        let f = &mut self.studio.program_form;
        f.said = Some(said);
        f.confirm = None;
        vec![]
    }

    /// H on a program: its hosts mode moves on (config.toml).
    fn form_hosts(&mut self) -> Vec<Out> {
        let Some(name) = self.form_picked() else {
            return vec![];
        };
        let Some(desk) = self.station.slots.as_mut() else {
            return vec![];
        };
        let said = desk.cycle_hosts(&name).unwrap_or_else(|e| e);
        // A preset was copied into config.toml: the pick follows the copy
        // (it is the one that changed).
        let n_presets = desk.programs.presets.len();
        let copy = desk
            .programs
            .user
            .iter()
            .position(|p| p.name() == name)
            .map(|i| n_presets + i);
        self.station.say(said.clone());
        let f = &mut self.studio.program_form;
        f.said = Some(said);
        f.confirm = None;
        if let Some(i) = copy {
            f.pick = i;
            if matches!(f.cursor, Some(Field::Program(_))) {
                f.cursor = Some(Field::Program(i));
            }
        }
        vec![]
    }

    /// E / > / C: on the meeting of the picked row when the RUNDOWN has
    /// the keys (else the one on now, else the next).
    pub(super) fn meeting_key(&mut self, c: char) -> Vec<Out> {
        let utc = self.clock.utc();
        let near = self
            .studio
            .slot_pick
            .clone()
            .filter(|_| self.schedule_focused());
        let outs = self.station.meeting_key(c, near.as_deref(), utc);
        self.station.slots_soon();
        outs
    }
}
