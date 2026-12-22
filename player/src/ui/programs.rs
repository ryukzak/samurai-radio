//! The Programs picker's keys (`P`, docs/rundown-design.md P8.2, P8.3):
//! ↑/↓ pick, Enter starts the program now (a second Enter confirms a
//! switch when one is on air), S makes it start by itself at its start on
//! its days (config.toml), H moves its hosts mode on (one, alternate,
//! by_daypart; config.toml), x stops the program on air, Esc or P closes.
//! On the program on air, the rest of today's run (not config.toml): the
//! keys + and - end it an hour later or earlier, n moves its news on (15,
//! 30, 60 min, none), h gives it the cast's next host (slots/rest.rs).
//! And the meeting keys: E ends the meeting now, > extends it by 5
//! minutes, C cancels its silence.

use super::*;
use crate::schedule_view::ProgramPicker;

impl Ui {
    /// P: opens (or closes) the picker on the program on air.
    pub(super) fn toggle_programs(&mut self) -> Vec<Out> {
        if self.programs.take().is_some() {
            return vec![];
        }
        let utc = self.clock.utc();
        let Some(desk) = self.station.slots.as_ref() else {
            self.station.say("the program clock is off (RADIO_SLOTS=0)");
            return vec![];
        };
        let on = desk.program_on_air(utc).map(|p| p.name.clone());
        let pick = desk
            .programs
            .all()
            .iter()
            .position(|p| Some(p.name()) == on.as_deref())
            .unwrap_or(0);
        self.programs = Some(ProgramPicker {
            pick,
            ..ProgramPicker::default()
        });
        vec![]
    }

    /// A key while the picker is open.
    pub(super) fn programs_key(&mut self, code: KeyCode) -> Vec<Out> {
        let utc = self.clock.utc();
        let Some(desk) = self.station.slots.as_mut() else {
            self.programs = None;
            return vec![];
        };
        let names: Vec<String> = desk
            .programs
            .all()
            .iter()
            .map(|p| p.name().to_string())
            .collect();
        let on = desk.program_on_air(utc).map(|p| p.name.clone());
        let Some(picker) = self.programs.as_mut() else {
            return vec![];
        };
        let picked = names.get(picker.pick).cloned();
        match code {
            KeyCode::Esc | KeyCode::Char('P') | KeyCode::Char('q') => {
                self.programs = None;
                vec![]
            }
            KeyCode::Up | KeyCode::Down => {
                let n = names.len().max(1);
                picker.pick = if code == KeyCode::Up {
                    (picker.pick + n - 1) % n
                } else {
                    (picker.pick + 1) % n
                };
                picker.confirm = None;
                picker.said = None;
                vec![]
            }
            KeyCode::Enter => {
                let Some(name) = picked else { return vec![] };
                if on.is_some() && picker.confirm.as_deref() != Some(name.as_str()) {
                    picker.confirm = Some(name);
                    return vec![];
                }
                let before = self.station.settings.air_mode;
                let mut outs = self.station.start_program(&name, utc);
                if self.station.settings.air_mode != before {
                    outs.extend(self.save_air_mode());
                }
                let date = crate::slots::local_date(utc);
                if let Some(p) = self
                    .station
                    .slots
                    .as_ref()
                    .and_then(|d| d.programs.find(&name))
                    && !p.runs_on(date)
                {
                    self.station
                        .say(format!("{name} does not usually run today; started anyway"));
                }
                self.programs = None;
                self.station.slots_soon();
                outs
            }
            KeyCode::Char('S') => {
                let Some(name) = picked else { return vec![] };
                let said = match desk.schedule_program(&name) {
                    Ok(s) => s,
                    Err(e) => e,
                };
                self.station.say(said.clone());
                if let Some(p) = self.programs.as_mut() {
                    p.said = Some(said);
                    p.confirm = None;
                }
                vec![]
            }
            KeyCode::Char('H') => {
                let Some(name) = picked else { return vec![] };
                let said = match desk.cycle_hosts(&name) {
                    Ok(s) => s,
                    Err(e) => e,
                };
                // A preset was copied into config.toml: the pick follows
                // the copy (it is the one that changed).
                let n_presets = desk.programs.presets.len();
                let copy = desk
                    .programs
                    .user
                    .iter()
                    .position(|p| p.name() == name)
                    .map(|i| n_presets + i);
                self.station.say(said.clone());
                if let Some(p) = self.programs.as_mut() {
                    p.said = Some(said);
                    p.confirm = None;
                    if let Some(i) = copy {
                        p.pick = i;
                    }
                }
                vec![]
            }
            KeyCode::Char('+' | '=' | '-' | 'n' | 'h') => {
                let KeyCode::Char(c) = code else {
                    return vec![];
                };
                let said = if picked.is_none() || picked != on {
                    Err("pick the program on air to change the rest of today's".to_string())
                } else {
                    match c {
                        '+' | '=' => desk.move_program_end(1, utc),
                        '-' => desk.move_program_end(-1, utc),
                        'n' => desk.cycle_program_news(utc),
                        _ => desk.cycle_program_host(utc),
                    }
                };
                let said = said.unwrap_or_else(|e| e);
                self.station.say(said.clone());
                if let Some(p) = self.programs.as_mut() {
                    p.said = Some(said);
                    p.confirm = None;
                }
                self.station.slots_soon();
                vec![]
            }
            KeyCode::Char('x') => {
                self.programs = None;
                self.station.stop_program(utc)
            }
            _ => vec![],
        }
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
