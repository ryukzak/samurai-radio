//! The airing state machine: each tick moves the airing on a phase
//! (`Idle -> Ducking -> Airing -> Restoring -> Idle`); what starts one
//! (a due row, "after this track", air now, auto mode, a preview), the
//! duck or radio break-in before it, and the end: aired/, the history, the
//! break-out or unduck after it.

use super::*;

impl Station {
    /// A pause while a jingle ducks: it is not on yet, so it goes. A
    /// scheduled row airs later; an "air now" one is dropped, and the LOG
    /// says so (AIR-7). The duck and the static go too.
    pub(super) fn cancel_ducking(&mut self, now: Instant, out: &mut Vec<Out>) {
        if !matches!(self.air, Air::Ducking { .. }) {
            return;
        }
        let Air::Ducking { item, .. } = std::mem::replace(&mut self.air, Air::Idle) else {
            return;
        };
        if item.entry.is_none() {
            let text = format!("cancelled: {} (paused before it went on air)", item.title);
            self.log(
                out,
                text,
                json!({"event": "cancelled", "id": item.id, "reason": "paused"}),
            );
        }
        self.duck = Ramp::new(self.duck.at(now), 1., now, MIN_DUCK).into();
        self.noise = Ramp::new(self.noise.at(now), 0., now, MIN_DUCK).into();
        self.sweep = Curve::hold(0., now);
    }

    /// Time passes: ramps step, a fade-out pauses, a duck ends and the
    /// segment starts, `segments/` is read.
    pub fn tick(&mut self, now: Instant, utc: DateTime<Utc>) -> Vec<Out> {
        let mut out = vec![];
        if now >= self.next_asap {
            self.next_asap = now + SCAN_EVERY;
            self.asap_tick(utc, &mut out);
            self.slots_tick(utc, now, &mut out);
        }
        if now.saturating_duration_since(self.log_pruned) >= LOG_PRUNE_EVERY {
            self.log_pruned = now;
            if let Some(path) = &self.log_path {
                crate::station_log::prune(path, utc);
            }
        }
        self.pause_when_faded(now, &mut out);
        self.skip_fade_step(now, &mut out);
        self.next_phase(now, utc, &mut out);
        self.volume_out(now, false, &mut out);
        self.static_out(now, false, &mut out);
        self.static_stop(now, &mut out);
        out
    }

    /// A fade to pause that is done: pause the music.
    fn pause_when_faded(&mut self, now: Instant, out: &mut Vec<Out>) {
        if self.pause_at.is_some_and(|at| now >= at) {
            self.pause_at = None;
            self.paused_since = Some(Local::now());
            self.volume_out(now, true, out);
            out.push(Out::Music(Command::SetPaused(true)));
            self.log(out, "paused", json!({"event": "fade", "direction": "out", "done": true, "volume": self.sent_volume}));
        }
    }

    /// A skip's fade-out: the jingle's volume steps down, then it stops.
    fn skip_fade_step(&mut self, now: Instant, out: &mut Vec<Out>) {
        let Air::Airing {
            skip: Some(start), ..
        } = &self.air
        else {
            return;
        };
        let t = now.saturating_duration_since(*start).as_secs_f64() / SKIP_FADE.as_secs_f64();
        if t >= 1. {
            out.push(Out::SegmentStop);
            self.finish(air::End::Skipped, now, out);
        } else {
            let v = (f64::from(self.app.volume) * (1. - t) * 100.).round() / 100.;
            out.push(Out::SegmentVolume(v));
        }
    }

    /// The airing moves on when its phase is over; idle, the next one may
    /// start.
    fn next_phase(&mut self, now: Instant, utc: DateTime<Utc>, out: &mut Vec<Out>) {
        match &self.air {
            Air::Ducking { until, .. } if now >= *until => self.go_on_air(now, utc, out),
            Air::Restoring { until, between } if now >= *until => {
                let between = *between;
                self.restored(between, now, out)
            }
            Air::Idle => self.idle(now, utc, out),
            _ => {}
        }
    }

    /// The duck is done: the segment starts.
    fn go_on_air(&mut self, now: Instant, utc: DateTime<Utc>, out: &mut Vec<Out>) {
        let Air::Ducking { item, .. } = std::mem::replace(&mut self.air, Air::Idle) else {
            return;
        };
        let sound = item.effect.then(|| self.settings.radio.clone());
        if self.noise_on {
            // The voice cuts in: the static settles under it.
            self.noise = self
                .settings
                .transition
                .under_voice(now, self.noise.at(now));
        }
        out.push(Out::SegmentPlay {
            path: item.audio.clone(),
            graph: jingle_graph(
                sound.as_ref().map(RadioSound::graph),
                self.settings.jingle_gain_db,
            ),
            volume: self.jingle_volume(),
        });
        let row = item
            .entry
            .and_then(|n| self.schedule.remove(n))
            .map(Box::new);
        let text = format!("ON AIR: {} {}", item.kind, item.id);
        let value = json!({
            "event": "on_air",
            "id": item.id,
            "kind": item.kind,
            "effect": if item.effect { "am_1930s" } else { "none" },
            "priority": item.ready.as_ref().map(|r| r.segment.priority),
            "music_volume": self.sent_volume,
            "static_volume": self.noise_on.then_some(self.sent_noise).flatten(),
            "scheduled": item.entry.is_some(),
            "between_tracks": item.between(),
        });
        self.air = Air::Airing {
            item,
            aired_at: utc,
            played: 0.,
            position: 0.,
            length: None,
            started: now,
            skip: None,
            sound,
            row,
        };
        self.log(out, text, value);
    }

    /// The music is back (or, between episodes, the static tail is over:
    /// the next jingle or episode follows).
    fn restored(&mut self, between: bool, now: Instant, out: &mut Vec<Out>) {
        self.air = Air::Idle;
        if between {
            self.log(
                out,
                "static tail done",
                json!({"event": "static_tail_done", "static_volume": self.sent_noise}),
            );
            return;
        }
        self.next_scan = now;
        self.volume_out(now, true, out);
        self.log(
            out,
            "music back",
            json!({"event": "music_back", "volume": self.sent_volume}),
        );
    }

    /// Nothing airs: between episodes the next jingle (or episode), else a
    /// due row, else (each [`SCAN_EVERY`]) a ready segment in auto mode.
    fn idle(&mut self, now: Instant, utc: DateTime<Utc>, out: &mut Vec<Out>) {
        if self.between.is_some() {
            self.air_between(now, out);
        } else if now >= self.next_due_check
            && !self.user_paused()
            && self.schedule.due(utc).is_some()
        {
            self.next_due_check = now + SCAN_EVERY;
            self.air_due(now, utc, out);
        } else if now >= self.next_scan {
            self.next_scan = now + SCAN_EVERY;
            self.idle_scan(now, utc, out);
        }
    }

    /// Auto mode reads `segments/`; the hold line says why nothing airs.
    fn idle_scan(&mut self, now: Instant, utc: DateTime<Utc>, out: &mut Vec<Out>) {
        // On the program clock only slots air by themselves.
        if self.settings.air_mode == AirMode::Auto && !self.slots_on() {
            self.scan(now, utc, out);
        } else {
            self.hold = None;
        }
        if self.schedule.due(utc).is_none() {
            self.waiting = None;
        }
        if self.hold.is_none() {
            self.hold = self.waiting.clone();
        }
    }

    /// An OnAir for a voiced jingle.
    fn item_of(j: &Jingle, entry: Option<u64>, how: How) -> Option<OnAir> {
        let ready = j.ready.clone()?;
        Some(OnAir {
            id: ready.segment.id.clone(),
            kind: ready.segment.kind.clone(),
            transcript: ready.segment.transcript.clone(),
            audio: ready.audio_path.clone(),
            effect: ready.segment.wants_radio_effect(),
            ready: Some(ready),
            title: j.title.clone(),
            entry,
            how,
            asap: false,
        })
    }

    /// Timed entries that are due: the first voiced one airs over the
    /// ducked music. One that is not voiced yet waits (it airs once it is).
    fn air_due(&mut self, now: Instant, utc: DateTime<Utc>, out: &mut Vec<Out>) {
        let due: Vec<Entry> = self
            .schedule
            .timed()
            .into_iter()
            .filter(|e| matches!(e.when, crate::schedule::When::At { at } if at <= utc))
            .cloned()
            .collect();
        let list = jingles::list(&self.dirs);
        let mut waiting = vec![];
        self.waiting = None;
        for e in due {
            match crate::jingles::find_in(&list, &e.jingle) {
                None => {
                    self.schedule.remove(e.n);
                    let text = format!("{} is gone: unscheduled", e.title);
                    self.log(
                        out,
                        text,
                        json!({"event": "unscheduled", "jingle": e.jingle, "reason": "gone"}),
                    );
                }
                Some(j) if !j.voiced() => waiting.push(e.title.clone()),
                Some(j) => {
                    let mut item = Self::item_of(j, Some(e.n), How::Scheduled).expect("voiced");
                    item.asap = crate::asap::is_asap_entry(&e);
                    self.hold = None;
                    self.duck_for(item, now, out);
                    return;
                }
            }
        }
        if !waiting.is_empty() {
            self.waiting = Some(format!(
                "waiting for {} to be voiced (v)",
                waiting.join(", ")
            ));
            self.hold = self.waiting.clone();
        }
    }

    /// Between episodes: the next "after this track" jingle, or the next
    /// episode when none is left.
    fn air_between(&mut self, now: Instant, out: &mut Vec<Out>) {
        let list = jingles::list(&self.dirs);
        let entries: Vec<Entry> = self.schedule.after_track().into_iter().cloned().collect();
        for e in entries {
            match crate::jingles::find_in(&list, &e.jingle) {
                None => {
                    self.schedule.remove(e.n);
                    let text = format!("{} is gone: unscheduled", e.title);
                    self.log(
                        out,
                        text,
                        json!({"event": "unscheduled", "jingle": e.jingle, "reason": "gone"}),
                    );
                }
                Some(j) if !j.voiced() => {
                    // Not voiced yet: it stays for the end of the next track.
                    if self.reported.insert(format!("between-{}", e.n)) {
                        let text =
                            format!("{} is text only: it waits for the next track end", e.title);
                        self.log(
                            out,
                            text,
                            json!({"event": "held", "jingle": e.jingle, "reason": "text only"}),
                        );
                    }
                }
                Some(j) if !self.reported.contains(&format!("aired-between-{}", e.n)) => {
                    self.reported.insert(format!("aired-between-{}", e.n));
                    let item = Self::item_of(j, Some(e.n), How::AfterTrack).expect("voiced");
                    self.duck_for(item, now, out);
                    return;
                }
                Some(_) => {}
            }
        }
        // Nothing left to air: the next episode.
        if let Some(c) = self.between.take().and_then(|b| b.next) {
            let before = self.before();
            let outs = vec![Out::Music(c)];
            self.track_music(before, &outs);
            out.extend(outs);
        }
        self.log(out, "next track", json!({"event": "music_resumes"}));
    }

    /// Enter in the studio: this jingle airs now over the ducked music.
    /// One that is still being written or voiced goes on the timeline
    /// now instead: the music plays on and it airs once it is voiced.
    pub fn air_now(&mut self, j: &Jingle, now: Instant, utc: DateTime<Utc>) -> Vec<Out> {
        let mut out = vec![];
        if !j.voiced() {
            self.air_when_voiced(j, utc, &mut out);
            return out;
        }
        if let Some(item) = self.on_air() {
            let text = format!("busy: {} is on air", item.id);
            self.log(
                &mut out,
                text,
                json!({"event": "air_now", "id": j.id, "refused": "on air"}),
            );
            return out;
        }
        if !matches!(self.air, Air::Idle) || self.between.is_some() {
            self.log(
                &mut out,
                "busy: wait a moment",
                json!({"event": "air_now", "id": j.id, "refused": "busy"}),
            );
            return out;
        }
        if let Some(item) = Self::item_of(j, None, How::AirNow) {
            let mut log = json!({"event": "air_now", "id": item.id, "jingle": j.key});
            log["library"] = json!(j.origin == jingles::Origin::Library);
            out.push(Out::Log(log));
            self.duck_for(item, now, &mut out);
        }
        out
    }

    /// Air now on a jingle without audio yet: a timed row at `utc` (once),
    /// so the normal break-in airs it as soon as it is voiced. Nothing
    /// touches the music meanwhile.
    fn air_when_voiced(&mut self, j: &Jingle, utc: DateTime<Utc>, out: &mut Vec<Out>) {
        let queued = self.schedule.timed().into_iter().any(|e| {
            e.jingle == j.key && matches!(e.when, crate::schedule::When::At { at } if at <= utc)
        });
        if !queued {
            self.schedule.add(
                &j.key,
                &j.title,
                &j.kind,
                crate::schedule::When::At { at: utc },
                "now (when voiced)",
                utc,
            );
        }
        let waiting = format!("waiting for {} to be voiced (v)", j.title);
        self.waiting = Some(waiting.clone());
        self.hold = Some(waiting.clone());
        self.log(
            out,
            waiting,
            json!({"event": "air_now", "id": j.id, "jingle": j.key, "waiting": "not voiced"}),
        );
    }

    /// Reads `segments/` and starts airing the best ready one, if the
    /// policy allows.
    fn scan(&mut self, now: Instant, utc: DateTime<Utc>, out: &mut Vec<Out>) {
        let log = segments::read_aired(&self.spool.aired);
        let mut done = log.ids.clone();
        done.extend(self.done.iter().cloned());
        let found = segments::scan(&self.spool.segments, utc, &done);
        for id in found.expired {
            if self.reported.insert(id.clone()) {
                let text = format!("skipped {id}: expired");
                self.log(
                    out,
                    text,
                    json!({"event": "skipped", "id": id, "reason": "expired"}),
                );
            }
        }
        for (path, why) in found.broken {
            let key = path.display().to_string();
            if self.reported.insert(key.clone()) {
                self.log(
                    out,
                    format!("bad segment {key}"),
                    json!({"event": "skipped", "file": key, "reason": why}),
                );
            }
        }
        let Some(best) = found.ready.into_iter().next() else {
            self.hold = None;
            return;
        };
        if self.user_paused() {
            self.hold = Some("paused".into());
            return;
        }
        let policy = Policy {
            min_gap_minutes: self.settings.min_gap_minutes,
            max_per_hour: self.settings.max_per_hour,
            breaking_skips_gap: self.settings.breaking_skips_gap,
        };
        let breaking = best.segment.kind == "breaking";
        match policy.check(&log, utc, breaking) {
            Err(Hold::Gap(free)) => {
                let local = crate::timefmt::hms(free);
                self.hold = Some(format!("next jingle at {local} (min gap)"));
            }
            Err(Hold::HourFull) => {
                self.hold = Some(format!("{} jingles this hour (max)", policy.max_per_hour));
            }
            Ok(()) => {
                self.hold = None;
                let item = OnAir {
                    id: best.segment.id.clone(),
                    kind: best.segment.kind.clone(),
                    transcript: best.segment.transcript.clone(),
                    audio: best.audio_path.clone(),
                    effect: best.segment.wants_radio_effect(),
                    title: best.segment.id.clone(),
                    ready: Some(best),
                    entry: None,
                    how: How::Auto,
                    asap: false,
                };
                self.duck_for(item, now, out);
            }
        }
    }

    /// Ducks the music; `item` starts when it is down. With the
    /// transition on: the radio break-in (static in, cross, voice).
    /// Between episodes nothing ducks.
    fn duck_for(&mut self, item: OnAir, now: Instant, out: &mut Vec<Out>) {
        if self.settings.transition.on {
            return self.break_in(item, now, out);
        }
        if item.between() {
            self.air = Air::Ducking { item, until: now };
            return;
        }
        let length = self.duck_length();
        let to = duck_factor(self.settings.duck_level);
        self.duck = Ramp::new(self.duck.at(now), to, now, length).into();
        let text = format!("ducking for {}", item.id);
        let value = json!({
            "event": "duck",
            "id": item.id,
            "from_volume": round2(self.music_volume(now)),
            "to_volume": round2(f64::from(self.app.volume) * to * self.fade.to),
            "level_percent": (self.settings.duck_level * 100.).round(),
            "seconds": round2(length.as_secs_f64()),
        });
        self.air = Air::Ducking {
            item,
            until: now + length,
        };
        self.log(out, text, value);
    }

    /// The radio break-in: the static starts (silent) and rises under the
    /// music, the music ducks as it peaks, and `item` starts after.
    fn break_in(&mut self, item: OnAir, now: Instant, out: &mut Vec<Out>) {
        if !self.noise_on {
            self.noise_on = true;
            self.sent_noise = None;
            self.sent_sweep = Some(0.);
            out.push(Out::StaticStart);
        }
        let t = self.settings.transition.clone();
        let to = duck_factor(self.settings.duck_level);
        let (env, voice_at) = t.break_in(
            now,
            self.duck.at(now),
            self.noise.at(now),
            to,
            item.between(),
        );
        if !item.between() {
            self.duck = env.music;
        }
        self.noise = env.noise;
        self.sweep = Ramp::smooth(self.sweep.at(now), 0., now, 0.2).into();
        let text = format!("break-in for {}", item.id);
        let value = json!({
            "event": "duck",
            "style": "break_in",
            "id": item.id,
            "between_tracks": item.between(),
            "from_volume": round2(self.music_volume(now)),
            "to_volume": if item.between() { Value::Null } else { json!(round2(f64::from(self.app.volume) * to * self.fade.to)) },
            "level_percent": (self.settings.duck_level * 100.).round(),
            "static_in": t.static_in,
            "overlap": if item.between() { 0. } else { t.overlap },
            "static_peak_volume": round2(f64::from(self.app.volume) * factor(t.static_peak)),
            "voice_in": round2(voice_at.saturating_duration_since(now).as_secs_f64()),
        });
        self.air = Air::Ducking {
            item,
            until: voice_at,
        };
        self.log(out, text, value);
    }

    /// A settings preview: the audio airs over ducked music (no aired
    /// file); `effect` plays it through the live radio effect.
    pub fn preview(&mut self, track: &str, audio: PathBuf, effect: bool, now: Instant) -> Vec<Out> {
        let mut out = vec![];
        if !matches!(self.air, Air::Idle) {
            self.log(
                &mut out,
                "busy: something is on air",
                json!({"event": "preview", "track": track, "refused": "on air"}),
            );
            return out;
        }
        let item = OnAir {
            id: format!("{track}-preview"),
            kind: "preview".into(),
            transcript: String::new(),
            audio,
            effect,
            ready: None,
            title: format!("{track} preview"),
            entry: None,
            how: How::Preview,
            asap: false,
        };
        self.duck_for(item, now, &mut out);
        out
    }

    /// The airing of `audio`, if it is the one coming or on air (a
    /// preview of it, or it airing for real).
    pub fn playing(&self, audio: &std::path::Path) -> Option<Playing> {
        let (item, coming, position, length) = match &self.air {
            Air::Ducking { item, .. } => (item, true, 0., None),
            Air::Airing {
                item,
                position,
                length,
                ..
            } => (item, false, *position, *length),
            _ => return None,
        };
        (item.audio == audio).then_some(Playing {
            how: item.how,
            coming,
            break_in: self.noise_on && self.settings.transition.on,
            position,
            length,
        })
    }

    /// Stops a preview of `audio` at once (esc on its DETAIL): the music
    /// comes back up as after a skip. Nothing is written to aired/, the
    /// history and the RUNDOWN stay as they are. `text` is the LOG line.
    /// Anything else on air is left alone (empty outs).
    pub fn cancel_preview(
        &mut self,
        audio: &std::path::Path,
        text: &str,
        now: Instant,
    ) -> Vec<Out> {
        let mut out = vec![];
        if self.playing(audio).is_none_or(|p| p.how != How::Preview) {
            return out;
        }
        let item = match std::mem::replace(&mut self.air, Air::Idle) {
            Air::Ducking { item, .. } => {
                // Not on yet: the duck and the static go back.
                self.duck = Ramp::new(self.duck.at(now), 1., now, MIN_DUCK).into();
                self.noise = Ramp::new(self.noise.at(now), 0., now, MIN_DUCK).into();
                self.sweep = Curve::hold(0., now);
                self.log(
                    &mut out,
                    text,
                    json!({"event": "preview_cancelled", "id": item.id, "at": 0.}),
                );
                return out;
            }
            Air::Airing { item, position, .. } => {
                out.push(Out::SegmentStop);
                self.log(
                    &mut out,
                    text,
                    json!({"event": "preview_cancelled", "id": item.id, "at": position}),
                );
                item
            }
            other => {
                self.air = other;
                return out;
            }
        };
        self.bring_music_back(item.between(), now, &mut out);
        out
    }

    /// An event from the segment mpv.
    pub fn segment_event(&mut self, event: &Event, now: Instant) -> Vec<Out> {
        let mut out = vec![];
        match event {
            Event::Position(p) => {
                if let Air::Airing {
                    played, position, ..
                } = &mut self.air
                {
                    *played = played.max(*p);
                    *position = *p;
                }
            }
            Event::Duration(d) => {
                if let Air::Airing { length, .. } = &mut self.air {
                    *length = Some(*d);
                }
            }
            Event::Ended(End::Finished) => self.finish(air::End::Completed, now, &mut out),
            Event::Ended(End::Failed(why)) => {
                self.finish(air::End::Failed(why.clone()), now, &mut out)
            }
            Event::Exited(words) => {
                let why = words.clone().unwrap_or_else(|| "mpv exited".into());
                self.finish(air::End::Failed(why), now, &mut out)
            }
            _ => {}
        }
        out
    }

    /// The segment ended (or failed, or the player quits): write aired/,
    /// bring the music back.
    pub(super) fn finish(&mut self, end: air::End, now: Instant, out: &mut Vec<Out>) {
        // (Any other phase is dropped too: an end while ducking or
        // restoring leaves the station idle, as it always did.)
        let Air::Airing {
            item,
            aired_at,
            played,
            position,
            ..
        } = std::mem::replace(&mut self.air, Air::Idle)
        else {
            return;
        };
        // A skip is recorded where it was cut.
        let played = if end.skipped() { position } else { played };
        match &item.ready {
            Some(ready) => {
                let played = if end.completed() {
                    played.max(ready.segment.duration_seconds)
                } else {
                    played
                };
                self.remember(Past::Jingle {
                    at: aired_at.with_timezone(&Local),
                    id: item.id.clone(),
                    kind: item.kind.clone(),
                    title: item.title.clone(),
                    seconds: played,
                    completed: end.completed(),
                    how: Some(item.how),
                });
                self.done.insert(ready.segment.id.clone());
                let aired = self.report_aired(&item, ready, aired_at, played, &end, out);
                self.slot_after_air(&item, aired_at, aired);
            }
            None => {
                let text = format!("{} done", item.id);
                self.log(
                    out,
                    text,
                    json!({"event": "preview_done", "id": item.id, "error": end.error()}),
                );
            }
        }
        self.bring_music_back(item.between(), now, out);
    }

    /// aired/ gets the segment (played to its end, skipped, or cut after
    /// half a second); one that did not play is reported, not written.
    fn report_aired(
        &mut self,
        item: &OnAir,
        ready: &segments::Ready,
        aired_at: DateTime<Utc>,
        played: f64,
        end: &air::End,
        out: &mut Vec<Out>,
    ) -> bool {
        let id = &ready.segment.id;
        if !(end.completed() || end.skipped() || played > 0.5) {
            let why = end.error().unwrap_or("it did not play");
            let text = format!("could not air {id}: {why}");
            self.log(
                out,
                text,
                json!({"event": "skipped", "id": id, "reason": why}),
            );
            return false;
        }
        let reason = item.aired_reason();
        let mut aired = false;
        match segments::write_aired(
            &self.spool.aired,
            &ready.segment,
            aired_at,
            played,
            end.completed(),
        ) {
            Ok(path) => {
                aired = true;
                let text = if end.skipped() {
                    format!("skipped {id} at {}", crate::timefmt::clock(played))
                } else if item.asap {
                    format!("aired {id} ({})", crate::asap::LABEL)
                } else {
                    format!("aired {id}")
                };
                self.log(
                    out,
                    text,
                    json!({
                        "event": "aired",
                        "reason": reason,
                        "id": id,
                        "file": path.display().to_string(),
                        "played_seconds": round2(played),
                        "completed": end.completed(),
                    }),
                );
            }
            Err(e) => {
                let text = format!("aired/ not written: {e:#}");
                self.log(
                    out,
                    text,
                    json!({"event": "error", "id": id, "message": format!("{e:#}")}),
                );
            }
        }
        aired
    }

    /// After a segment: the break-out (static tail) when the static runs
    /// and the break-in is on, else the plain unduck.
    fn bring_music_back(&mut self, between: bool, now: Instant, out: &mut Vec<Out>) {
        if self.noise_on && self.settings.transition.on {
            self.break_out(between, now, out);
        } else {
            self.unduck(between, now, out);
        }
    }

    /// The break-out: static tail, then the music (or the next episode)
    /// while the static fades.
    fn break_out(&mut self, between: bool, now: Instant, out: &mut Vec<Out>) {
        let t = self.settings.transition.clone();
        let (env, back_at) = t.break_out(now, self.duck.at(now), self.noise.at(now), between);
        if !between {
            self.duck = env.music;
        }
        self.noise = env.noise;
        self.sweep = env.sweep;
        let until = if between {
            back_at
        } else {
            self.duck.ends_at()
        };
        self.air = Air::Restoring { until, between };
        self.log(
            out,
            "static tail, music coming back",
            json!({
                "event": "unduck",
                "style": "break_out",
                "between_tracks": between,
                "static_out": t.static_out,
                "music_return": if between { 0. } else { t.music_return },
                "tuning_sweep": t.tuning_sweep,
                "seconds": round2(until.saturating_duration_since(now).as_secs_f64()),
            }),
        );
    }

    /// No break-in (off, or switched off mid-air): any static fades and
    /// the music comes back up; between episodes the break goes on.
    fn unduck(&mut self, between: bool, now: Instant, out: &mut Vec<Out>) {
        self.noise = Ramp::new(self.noise.at(now), 0., now, MIN_DUCK).into();
        self.sweep = Curve::hold(0., now);
        if between {
            // The music was stopped, not ducked.
            self.air = Air::Idle;
            return;
        }
        let length = self.duck_length();
        self.duck = Ramp::new(self.duck.at(now), 1., now, length).into();
        self.air = Air::Restoring {
            until: now + length,
            between: false,
        };
        self.log(
            out,
            "music coming back",
            json!({"event": "unduck", "seconds": round2(length.as_secs_f64())}),
        );
    }
}

/// How often the LOG file drops its lines older than 48 hours.
const LOG_PRUNE_EVERY: std::time::Duration = std::time::Duration::from_secs(3600);
