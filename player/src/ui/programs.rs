//! The PROGRAM row's keys (the top of the day view's RUNDOWN; its DETAIL
//! is the form in program_form.rs). `p` picks the row with the keys in its
//! form; ⏎ on the row enters it too. ↑/↓ choose a field (Ends, News, Host,
//! [apply], [cancel], then each program), ←/→ change the PENDING end
//! (an hour on / back), news (as planned, every 15, 30, 60 min, none) or
//! host (each speaker of the cast); nothing is written until ⏎ (or a
//! click) on [apply]; [cancel] / esc drops them. On a program: ⏎ starts it
//! (a second ⏎ confirms a switch when one is on air), S makes it start by
//! itself at its start on its days, H moves its hosts mode on (both in
//! config.toml); x stops the program on air.
//! And the meeting keys: E ends the meeting now, > extends it by 5
//! minutes, C cancels its silence.

use super::*;
use crate::program_form::{self, Field, Hit, ROW};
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
        let first = program_form::fields(desk, utc).first().copied();
        let on = desk.program_on_air(utc).map(|p| p.name.clone());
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
        f.cursor = first;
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
        let fields = program_form::fields(self.station.slots.as_ref()?, utc);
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
                me.studio.program_form.pick = p;
                me.studio.program_form.confirm = None;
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
                    self.studio.program_form.pick = p;
                    self.form_start()
                }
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
                    f.pick = p;
                    f.confirm = None;
                }
                vec![]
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
                let ids: Vec<String> = desk.cast.speakers.iter().map(|s| s.id.clone()).collect();
                let single = program_form::single_host(desk, utc);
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

    /// ⏎ on a program / [start]: starts it now; when one is on air, the
    /// first asks, the second switches.
    fn form_start(&mut self) -> Vec<Out> {
        let utc = self.clock.utc();
        let Some(name) = self.form_picked() else {
            return vec![];
        };
        let on = self
            .station
            .slots
            .as_ref()
            .and_then(|d| d.program_on_air(utc))
            .map(|p| p.name.clone());
        let f = &mut self.studio.program_form;
        if on.is_some() && f.confirm.as_deref() != Some(name.as_str()) {
            f.confirm = Some(name);
            return vec![];
        }
        let before = self.station.settings.air_mode;
        let mut outs = self.station.start_program(&name, utc);
        if self.station.settings.air_mode != before {
            outs.extend(self.save_air_mode());
        }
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
        let first = self
            .station
            .slots
            .as_ref()
            .and_then(|d| program_form::fields(d, utc).first().copied());
        let f = &mut self.studio.program_form;
        f.drop_pending();
        f.said = said;
        if f.cursor.is_some() {
            f.cursor = first;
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

    /// The program changed the air mode: saved like `A` saves it.
    pub(super) fn save_air_mode(&mut self) -> Vec<Out> {
        let to = match self.station.settings.air_mode {
            AirMode::Manual => "manual",
            AirMode::Auto => "auto",
        };
        let mode = self.station.settings.air_mode;
        let out = self
            .form
            .set_setting("player", "air_mode", SettingValue::Text(to.into()));
        let outs = self.form_out(out);
        // The form may have no player tab (tests): keep the program's.
        self.station.settings.air_mode = mode;
        outs
    }
}

use crate::player_settings::AirMode;
use crate::settings::SettingValue;
