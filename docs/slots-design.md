# Slots: a program clock replaces the timeline

Status: design for review (S1, branch `track/slots-contract`). Contract: `contracts/slots.v1.schema.json`
and contracts/README.md "Program clock and slots (v1, additive)". User's ask (2026-12-19): "replace timeline
by schedule with slots for jingles", then "let's go".

## 1. In one paragraph

The station gets a program clock, like a real station's hour wheel: every hour at :00 a station id with
the time, :15 news, :30 repo and CI weather, :45 news, and every day at 17:30 the end-of-day retro. The clock
lives in `config.toml` [schedule]; each day it is expanded into slots in `state/slots-YYYY-MM-DD.json`. The
writer fills the slots 30 to 60 minutes ahead (`radio-writer plan`), skipping a news slot when there is
nothing new; the voice voices the scripts as it does today; the player airs ready slots (AUTO) or shows
them as suggestions (MANUAL). Calendar reminders, breaking news and merge news become one-off HARD slots
in the same file. In the TUI, the SCHEDULE panel takes the TIMELINE's place and job.

## 2. Terms

| Term | Meaning |
|---|---|
| clock | The template: `[[schedule.clock]]` entries, `at = "MM"` (hourly, inside `hours`) or `"HH:MM"` (daily). A daily entry replaces an hourly entry at the same minute (17:30 retro replaces the 17:30 weather). |
| slot | One planned airing: id, time, kind, state, the script/segment that fills it. |
| soft slot | All clock slots. Airs inside `[at, at + window_minutes]`, preferring an episode boundary, never cutting off a mix. Window passed without airing: `missed` (`late`). |
| hard slot | Reminders, breaking news, merge news (and user slots marked hard). Airs at `at` exactly with the radio break-in, over the music (ducked), as today's timed rows do. |
| one-off slot | A slot not from the clock: `origin` reminder, breaking, merge, user, migrated. |
| lead | How far ahead the writer fills (`lead_minutes`, default 45). |
| MANUAL / AUTO | The existing `[player] air_mode`. MANUAL: slots fill and wait as suggestions; only merge news airs by itself. AUTO: ready slots air by themselves. |
| news rules | `news_min_gap_minutes` (10) and `news_max_per_hour` (3), over news airings (kind news, any origin except breaking). Breaking and "air now" are exempt but still count for later news. |

Slot states and who moves them:

```
              writer plan                  writer             voice (implicit)      player            player
  empty ──▶ planned ──▶ writing ──▶ voicing ──────────────▶ ready ──────────▶ aired
    │          │           │          (script_id set)        (segment_id set)   (aired_at, aired/ record)
    │          └───────────┴──▶ skipped  (writer: nothing_new | nothing_changed | news_gap | news_cap | off_hours)
    ├──▶ skipped (user: X)  ◀──▶ empty (user: X again, un-skip; only while the slot can still air)
    └──▶ missed  (player: late, window/time passed not aired; expired: segment expired before airing)
```

The voice writes nothing new: the player derives `ready` from the segment whose `script_id` equals the
slot's `script_id`. A slot whose script the voice failed stays `voicing` until its time passes, then
`missed` (`late`, `note` = the voice's `last_failure.reason`).

## 3. Files (summary of the contract)

- `config.toml` [schedule]: `enabled`, `hours` ("09:00-18:00"), `days` (mon..fri), `lead_minutes` (45),
  `news_min_gap_minutes` (10), `news_max_per_hour` (3), `[[schedule.clock]]` entries (`at`, `kind`,
  `routine?`, `hardness` soft, `window_minutes` 15, `policy` always | if_news | if_due, `label?`, `days?`).
  Built-in default = `contracts/fixtures/config/schedule.toml`. `air_mode` stays in [player].
- `state/slots-YYYY-MM-DD.json`: `{v, date, tz, rev, clock_hash, slots[]}`. Slot ids are stable
  (`20261218-1415-news`, `20261218-1400-routine-time_check`, `20261218-1425-reminder-a1b2c3d4`,
  `20261218-1312-merge-4ddebbf`, `20261218-1440-user-1`); moving a slot changes `at`, not `id`.
- Every write: `flock` on `slots-YYYY-MM-DD.json.lock`, re-read, change own fields, bump `rev`, tmp + rename,
  unlock. Never hold the lock across an LLM call or rendering. Field ownership: README table.
- Scripts written for a slot: `scripts/slot-<slot id>.script.json` (`-r2`, `-r3` on regenerate, with
  `replaces`). No new script or segment fields.

## 4. Writer: `radio-writer plan`

```
radio-writer plan [--until HH:MM | --ahead MIN] [--slot ID]... [--regenerate] [--date YYYY-MM-DD]
                  [--dry-run] [--json-progress] [--json] [--no-llm]
```

| Flag | Meaning |
|---|---|
| (none) | Fill every fillable slot due from now up to now + `lead_minutes`. |
| `--until HH:MM` | Up to this local time today (a time earlier than now means tomorrow; then both day files are touched). |
| `--ahead MIN` | Up to now + MIN minutes (overrides `lead_minutes`). |
| `--slot ID` | Only these slots, whatever their time (the TUI's "fill now"). Repeatable. Ignores `--until`. |
| `--regenerate` | With `--slot`: write a new version even if the slot is voicing/ready (`slot-<id>-rN`, `replaces` the old script; the old segment stays ready until the new one is voiced). Works on a locked slot (the user asked) and keeps it locked. Without `--slot`: an error. |
| `--date` | Plan another day's file (tests, catch-up). Default: today. |
| `--dry-run` | Read only: print what would happen per slot (fill with which sources, skip with which reason, wait), write nothing (no day file, no scripts, no ledger). |
| `--json-progress` | JSON lines on stdout while working (below), for the TUI. Human log goes to stderr. |
| `--json` | With `--dry-run`: the plan as one JSON document instead of a table. |
| `--no-llm` | Template words only (tests, demos, no Claude). |

Exit codes: 0 done (also when nothing was to do), 1 error, 3 another `plan` holds `state/writer/plan.lock`
(single instance; the TUI shows "already planning").

`--json-progress` lines (one object per line, `"v":1`):

```json
{"v":1,"event":"start","date":"2026-12-18","until":"2026-12-18T13:56:00Z","slots":4}
{"v":1,"event":"slot","id":"20261218-1430-routine-weather","state":"writing","headline":"sansara: 2 red runs"}
{"v":1,"event":"slot","id":"20261218-1430-routine-weather","state":"voicing","script_id":"slot-20261218-1430-routine-weather"}
{"v":1,"event":"slot","id":"20261218-1515-news","state":"empty","wait":"decides at 15:10: nothing new yet"}
{"v":1,"event":"slot","id":"20261218-1315-news","state":"skipped","reason":"nothing_new"}
{"v":1,"event":"done","filled":1,"skipped":1,"waiting":1,"unchanged":1,"errors":0}
```

What it does, per slot, soonest first:

1. Open (or create, from the clock) the day file. If `clock_hash` differs from the current [schedule], re-expand
   (README "Expansion").
2. Pick candidates: `at` within `[now - window, until]` (or `--slot`), state `empty`, or `planned`/`writing`
   left over by a dead run (no live `plan.lock` holder), not `locked`, origin not `merge` (merge news has its
   own path: `git-news --air-asap`). Locked, voicing, ready, aired, skipped, missed: unchanged.
3. Policy check:
   - `always` (routines, retro, user slots with a `brief`): fill.
   - `if_news` (news): the pool = inbox items not archived, not aired, and not in `source_ids` of any slot of the
     day in planned..aired. Items of a `missed` or writer-`skipped` slot return to the pool (that is the fold:
     the next news slot covers them, its headline says so). Empty pool: leave the slot `empty` until
     `at - 5 min` (more news may come), then `skipped` (`nothing_new`).
   - `if_due` (weather): the repo/CI state changed since the last aired weather slot today (first weather of
     the day always fills); otherwise `skipped` (`nothing_changed`).
   - News rules: if a news airing (aired, ready or hard news) leaves no point in `[at, at + window]` that is
     `news_min_gap_minutes` from it, or the hour already holds `news_max_per_hour`: `skipped` (`news_gap` /
     `news_cap`); its items stay in the pool.
4. Lock, re-read, set `planned` + `source_ids` + `headline`, unlock. Lock, set `writing`, unlock.
5. Write the script (existing generators: `routine`, `retro`, the news composer with the picked items; the
   slot's `brief` is passed as the instruction; claude, then the template fallback as today) to
   `scripts/slot-<id>.script.json` (`air_hint {mode: at, at}`).
6. Lock, re-read: if the slot is still `writing` and not `locked`, set `voicing` + `script_id`; otherwise
   (the user skipped, locked or edited it meanwhile) delete the script and leave the slot as it is.

Idempotent: a second run with nothing new changes nothing and writes no file (no `rev` bump). Ids are
stable, so a crashed run is resumed by the next one. `locked` is always respected (except `--regenerate`
on that slot).

Where it runs: `radio-writer watch` (already running under `make station`) calls the same code every minute,
so no new process is needed. Other writer paths that make slots:

- Calendar (`calendar` poller / `reminder`): for each reminder it writes, it adds a one-off `hard` slot
  (`origin: reminder`, at = event start - lead, `event_uid`, id `...-reminder-<hash8 of uid+start>`), state
  `voicing` with the script. Moved or cancelled event: the slot is `skipped` (`superseded`) and a new one made.
- Breaking (`watch`): a breaking script gets a one-off `hard` slot (`origin: breaking`, at = now), `voicing`.

## 5. Voice

No change. It voices every script in `scripts/` as today, slot scripts included.

## 6. Player

### 6.1 Reading the day

Every second (with the spool scan), re-read today's day file when its `rev`/mtime changed; create it from
the clock if missing (same expansion as the writer). At local midnight switch files (yesterday's slots that
are still `ready` with a window past midnight stay airable). Derive `ready`: a `voicing` slot whose
`script_id` has a segment in `segments/` becomes `ready` (lock + write, `segment_id` set).

### 6.2 When a slot airs

- **Hard slot**: at `at`, with the break-in (sting, duck), as today's timed row. In MANUAL only `merge`
  slots air by themselves; a reminder or breaking slot in MANUAL blinks in SCHEDULE and NOW ("ready, Enter
  to air"); the user decides. Not ready at `at`: it airs as soon as it is ready while still useful (reminder:
  before the event starts; breaking: within 30 min); otherwise `missed` (`late`).
- **Soft slot** (AUTO): the first moment in `[at, at + window]` when it is ready and the news rules allow:
  1. an episode boundary inside the window (between mixes: the old "after this track"), else
  2. over the music (ducked, no flash sting), at `at` or as soon as it becomes ready inside the window.
  Rule 2 exists because the music is Music For Programming: one mix is 60 to 90 minutes, so a 15-minute window
  rarely contains a track end. Never cuts a mix off. Window passed: `missed` (`late`).
- **Collisions**: two slots due together air one after the other (3 s apart, like merge news today),
  hard first, then by `at`; a soft slot never interrupts a jingle on air; it waits (inside its window).
- **News rules** are checked at airing time too (the writer's check can be stale): a news slot that would
  break the gap waits until the gap is over if that is inside its window; otherwise `skipped` (`news_gap` /
  `news_cap`). Breaking and air-now are exempt.
- **Expiry**: a ready slot whose segment has passed `expires_at` is `missed` (`expired`); it never airs
  (fx-004 rule).
- **Aired**: the player writes the `aired/` record as today, then the slot: `aired`, `aired_at`.
- **Restart**: state is in the day file, so a restart (merge, crash) resumes it. A soft slot whose window
  passed while the player was down is `missed` (`late`); a hard slot whose time passed less than 2 minutes ago
  still airs.

### 6.3 MANUAL vs AUTO

| | MANUAL (default) | AUTO |
|---|---|---|
| clock slots | filled by the writer, shown as suggestions (`ready` = "waits for you") | air by themselves (6.2) |
| reminder / breaking (hard) | blink; Enter airs | air at `at` |
| merge news (hard) | air by themselves (approved exception) | same |
| user slots | air by themselves if the user added them with a time (the user asked) | same |
| Enter on a slot | air now (exempt from news rules) | same |

`A` (and a click on `[MANUAL|auto]` in the header) toggles `[player] air_mode` in config.toml. The old
AUTO behaviour ("any ready segment in segments/ airs within the gap and cap") is replaced: in AUTO only slots
air; a jingle that is not in a slot airs when the user puts it in one (`t`) or plays it (Enter in the studio).

## 7. TUI

### 7.1 Layout (170 x 60)

Left column (72): NOW, SCHEDULE (was TIMELINE, same place and size), STATION, LOG. Right: JINGLE STUDIO
(unchanged, plus a "selected slot" card). Focused panel has a heavy border.

```
╔════════════════════════════════════════════════════════════════════════════════════════════════════════════════════════════════════════════════════════════════════════╗
║ ▶ ON AIR · #78 Nicolas Tilly   [MANUAL|auto]  slots: 2 ready, 1 voicing, 1 writing    voice: 1 queued    vol ▮▮▮▮▮▮▯▯  14:11:07                                        ║
╚════════════════════════════════════════════════════════════════════════════════════════════════════════════════════════════════════════════════════════════════════════╝
┌─ NOW ────────────────────────────────────────────────────────────────┐┌─ JINGLE STUDIO  (unchanged: drafts, inbox, library, editor) ───────────────────────────────────┐
│ ▶ #78 Nicolas Tilly                       mix · 64 min               ││ [w] write  [i] routine  [r] retro  [g] git news  [p] playlist  [f] kind filter                 │
│ ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━──────────────── 41:12 / 64:00││                                                                                                │
│ next slot 14:15 NEWS · ready · waits for you (MANUAL)                ││ READY · 4                                                          generated                   │
│ then  14:18 ROUTINE·station_id · ready · locked                      ││   NEWS     codegen 0.9 released; sansara CI back to green     slot 14:15  3 min ago            │
│ mix ends ~14:34 · next #79 Sarah Davachi                             ││   ROUTINE  Station id                                         slot 14:18  2 h ago              │
│ air mode MANUAL: ready slots wait; merge news airs by itself         ││   NEWS     merge: p-lane airing state machine        aired 13:12  58 min ago                   │
└──────────────────────────────────────────────────────────────────────┘│   ROUTINE  time check 14:00                           aired 14:04  11 min ago                  │
┏━ SCHEDULE · Fri 18 Dec · clock 09-18 · lead 45 min ━━━━━━━━━━━━━━━━━━┓│                                                                                                │
┃  ▲ 9 earlier (09:00 intro … 12:45)                     [h] hide past ┃│ WRITING / VOICING · 3                                                                          │
┃ 13:00 ✓ ROUTINE·time_check  station id + time         aired 13:03    ┃│   ROUTINE  reminder: Daily stand-up 14:30            slot 14:25  voicing                       │
┃ 13:12 ✓ NEWS  HARD merge    Merged: p-lane airing state     aired    ┃│   ROUTINE  weather                                   slot 14:30  writing                       │
┃ 13:15 – NEWS                skipped: news gap (merge at 13:12)       ┃│   NEWS     codegen docs site (edited by you)         slot 14:45  voicing                       │
┃ 13:30 – ROUTINE·weather     skipped: nothing changed                 ┃│                                                                                                │
┃ 13:45 ✗ NEWS                missed (late) → stories go to 14:15      ┃│ INBOX · 6 new                                                                                  │
┃ 14:00 ✓ ROUTINE·time_check  station id + time         aired 14:04    ┃│   gh   atomic-ehr/codegen #512 docs site                    → slot 14:45                       │
┃ ── now 14:11 ─────────────────────────────────────────────────────   ┃│   ci   HealthSamurai/sansara run 8815 failed                → slot 14:30                       │
┃       ♪ #78 Nicolas Tilly · mix, plays on under the jingles ~14:34   ┃│   ci   HealthSamurai/sansara run 8816 failed                → slot 14:30                       │
┃▸14:15 ● NEWS                ready · codegen 0.9 released; sansar…    ┃│   blog Health Samurai: FHIR in 2027                         free → 14:45 / 15:15               │
┃         soft · window to 14:30 · airs over the mix (no track end)    ┃│   gh   ryukzak/samurai-radio #61 slots contract             free                               │
┃ 14:18 ● ROUTINE·station_id  ready · Station id (moved)     locked    ┃│   cal  Daily stand-up 14:30 Kyoto room                      → slot 14:25 (reminder)            │
┃ 14:25 ◐ ROUTINE·reminder    HARD voicing · Daily stand-up 14:30      ┃│                                                                                                │
┃ 14:30 ◐ ROUTINE·weather     writing · sansara: 2 red runs            ┃│ SELECTED SLOT · 14:15 NEWS · soft, window 14:15–14:30 · clock · policy if_news                 │
┃       ♪ #79 Sarah Davachi · mix                    ~14:34–15:31      ┃│   state ready · script slot-20261218-1415-news · segment ready 14:09 · 21 s                    │
┃ 14:40 ○ NEWS  user          planned · Birthday shout-out             ┃│   sources: gh:atomic-ehr/codegen:release:v0.9.0, ci:HealthSamurai/sansara:run:8812             │
┃ 14:45 ◐ NEWS                voicing · codegen docs site   locked     ┃│   (from 13:45, missed: stories folded in)                                                      │
┃ 15:00 · ROUTINE·time_check  empty · fills from 14:15                 ┃│                                                                                                │
┃ 15:15 · NEWS                empty · fills from 14:30                 ┃│   "Flash! Codegen version nought point nine is out the door, folks, and over on                │
┃ 15:30 · ROUTINE·weather     empty · fills from 14:45                 ┃│    Sansara the build lights are back to green. Samurai Radio, keeping you posted!"             │
┃       ♪ #80 Ryan Teague · mix                      ~15:31–16:40      ┃│                                                                                                │
┃ 15:45 · NEWS                empty · fills from 15:00                 ┃│   [Air now]  [Regenerate]  [Edit]  [Lock]  [Skip]  [Move]                                      │
┃ 16:00 · ROUTINE·time_check  empty                                    ┃│                                                                                                │
┃ 16:15 · NEWS                empty                                    ┃│                                                                                                │
┃ 16:30 · ROUTINE·weather     empty                                    ┃│                                                                                                │
┃ 16:45 · NEWS                empty                                    ┃│                                                                                                │
┃  ▼ 4 later (17:00 … 17:45 · 17:30 RETRO end of day)                  ┃│                                                                                                │
┃                                                                      ┃│                                                                                                │
┃ ✓aired ●ready ◐writing/voicing ○planned ·empty –skipped ✗missed      ┃│                                                                                                │
┃ Enter air now  F fill  R regen  e edit  L lock  X skip  m move  a add┃│                                                                                                │
┃                                                                      ┃│                                                                                                │
┗━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┛│                                                                                                │
┌─ STATION ────────────────────────────────────────────────────────────┐│                                                                                                │
│ writer  plan · filled 14:30 weather · next run 14:12      ok         ││                                                                                                │
│ voice   voicing reminder-fixture-standup-1430 (1 queued)  ok         ││                                                                                                │
│ station master 00a6164 · merge news aired 13:12                      ││                                                                                                │
└──────────────────────────────────────────────────────────────────────┘│                                                                                                │
┌─ LOG ────────────────────────────────────────────────────────────────┐│                                                                                                │
│ 14:11:02 writer: 14:30 weather → writing (2 CI items)                ││                                                                                                │
│ 14:10:00 writer: 14:15 news → voicing (slot-20261218-1415-news)      ││                                                                                                │
│ 14:09:40 player: 14:15 news ready (MANUAL: waits for you)            ││                                                                                                │
│ 14:04:09 aired 14:00 time check                                      ││                                                                                                │
│ 14:00:05 player: 13:45 news missed (late, not voiced in time)        ││                                                                                                │
│ 13:16:02 player: 13:15 news skipped (news gap: merge at 13:12)       ││                                                                                                │
│ 13:12:25 aired merge news: p-lane airing state machine               ││                                                                                                │
│ 13:11:00 user: added slot 14:40 "Birthday shout-out"                 ││                                                                                                │
└──────────────────────────────────────────────────────────────────────┘└────────────────────────────────────────────────────────────────────────────────────────────────┘
 q quit  space pause  n next  Tab focus  s settings  A auto on/off  ? help                                                                                                
```

Row anatomy (SCHEDULE): `HH:MM` (the slot's `at`; aired rows: the slot time, the airing time at the right),
state glyph (`✓` aired, `●` ready, `◐` writing/voicing, `○` planned, `·` empty, `–` skipped, `✗` missed), kind
badge in the kind colour (`ROUTINE·time_check`, `NEWS`, `RETRO`, `BREAKING`), `HARD` and origin (`merge`,
`user`, `reminder`) when not a plain clock slot, then the state word and the headline (or the skip/miss
reason), `locked` at the right. The selected row gets a second line: hardness, window, how it will air
("airs over the mix", "airs at the 14:34 mix change", "waits for you (MANUAL)"). Music between slots is one
dim line per mix (`♪ #79 Sarah Davachi · mix ~14:34-15:31`), not one row per minute. A `── now 14:11 ──` rule
separates past from future; the list opens scrolled so "now" is in the upper third.

### 7.2 Keys (SCHEDULE focused) and mouse

| Key | Action | Mouse |
|---|---|---|
| Up/Down, PgUp/PgDn | select slot | click a row; wheel scrolls |
| Enter | air now (exempt from news rules; a not-ready slot: fill now, then air when voiced) | double-click |
| F | fill now: `radio-writer plan --slot ID --json-progress` (empty/skipped/missed slots) | `[Fill]` in the card |
| R | regenerate: `plan --slot ID --regenerate` (asks once when it already aired) | `[Regenerate]` |
| e | edit: opens the studio editor on the slot's script (via its draft); publish sets `script_id`, `locked` | `[Edit]` |
| L | lock / unlock (writer never replaces a locked slot) | `[Lock]` |
| X | skip / un-skip (`reason: user`); on a user or migrated slot: delete (asks) | `[Skip]` |
| m | move: then Up/Down = -/+5 min, Shift = 1 min, Enter = done, Esc = cancel; a soft slot moved past its window keeps its window length | drag the row |
| a | add one-off slot at the selected place: kind, soft/hard, time, then a brief (writer fills) or a jingle from the studio (`ready`, `locked`) | right-click a row or a mix line: "add slot here" |
| t (studio focused) | put the selected jingle into a slot: the picker lists the next slots plus "new slot at..." (replaces today's after-track / in-N-min / at-clock picker) | drag a studio jingle onto a slot row |
| h | hide / show past rows | `[h] hide past` |
| A (global) | toggle MANUAL / AUTO | click `[MANUAL\|auto]` |

Studio letters (g i r o R h f w e v t x p) keep their meaning when the STUDIO has focus; with SCHEDULE focused,
R e h act on the slot.

### 7.3 What replaces the timeline's features

| Timeline today | Schedule |
|---|---|
| Played history rows (music from player history, jingles from `aired/`) | Past slots with `✓ aired` and the airing time; mixes as one dim line each; aired jingles that had no slot (manual Enter in the studio) appear as `user` slots made at airing time (`state: aired`), so the day file is the full log of the day |
| Aired marks, transcript on an aired row | Same on aired slot rows: Enter on an aired slot opens the transcript (the airing header + text), `R` asks before re-airing |
| Planned rows computed from durations | Slots at clock times; the selected row says how it will air (boundary or over the mix) |
| Drag / move a row | `m` / drag a slot (changes `at`, keeps `id`) |
| Add at a slot (Add here, after this track, before episode N) | `a` / right-click "add slot here"; on a mix line: an `anchor` slot (after_track / before_episode) |
| Pending rows "writing..." | Slot states `planned`/`writing`/`voicing` from the day file + `--json-progress` |
| Merge news placeholder ("merge news: writing / voicing") | Same placeholder row until the merge segment appears, then a `merge` hard slot |
| `t` schedule picker (after this track / in N min / at HH:MM) | Slot picker (7.2) |
| Double-click a row to play | Double-click a slot: air now |

## 8. Compatibility and migration

- S1 (this branch) changes no program. Old players ignore day files.
- The writer milestone (S2) only adds `plan` and writes day files + scripts; on today's player those scripts
  appear in the studio as ready jingles and air only when picked (MANUAL), so S2 can merge first.
- The player milestone that reads slots migrates `state/player-schedule.json` once into `migrated` slots
  (README "Compatibility"), renames it `.migrated`, and from then on writes only the day file.
  `player-asap.json` stays as the merge-news ledger.
- `air_mode = "auto"` changes meaning (only slots air). Documented in the player settings help text.

## 9. Milestones

| Step | Track | What | Demo |
|---|---|---|---|
| S1 | contracts | slots v1 schema, fixtures, validator, this doc | `python3 contracts/validate.py` |
| S2 | writer | clock expansion, day file I/O with flock, `plan` (all flags), policies, news rules, fold, watch calls plan, reminder/breaking one-offs | `make demo-slots-plan` (fake clock, fixture inbox, `--no-llm`, prints the day before/after) |
| S3 | player | read the day file, SCHEDULE panel replaces TIMELINE (read-only), ready derivation, migration | `make demo-slots-view` (headless dump at 170x60) |
| S4 | player | airing (soft/hard, MANUAL/AUTO, rules, missed/expired), keys and mouse, `plan` spawn | `make demo-slots-air` (`--ao=null`, fake clock at x60 speed) |
| S5 | all | end-to-end: station runs a day with fake clock, stub voice; polish | `make demo-slots-day` |

## 10. Test plan

Contract (S1, done): fixtures validate; broken copies fail (duplicate id, wrong date, unsorted, skipped
without reason, ready without segment, routine on a news slot, bad clock `at`, unknown key) - checked by hand
with `validate.py` on mutated copies.

Writer (S2), unit + fixture tests with a fake clock and `--no-llm`:
- Expansion: default clock on a weekday 09-18 = 36 slots (35 hourly + the 17:30 retro, which replaces the 17:30 weather), no
  slots on Saturday, ids stable across runs; a changed clock adds/removes/supersedes only future slots.
- Same input twice = byte-identical file, no `rev` bump on the second run (idempotent).
- Policies: `if_news` with an empty pool waits until at-5 then `nothing_new`; `if_due` weather skips when CI
  did not change; items never in two slots; items of a missed slot fold into the next news slot.
- News rules: a merge news at 13:12 skips 13:15 (`news_gap`) but not 13:45; a fourth news in an hour is `news_cap`.
- Locked slots untouched; `--regenerate` writes `-r2` with `replaces`; a slot skipped by the user during
  writing keeps `skipped` and the script is deleted.
- Concurrency: two `plan` processes (exit 3 for the second); a writer and a fake player updating the file in
  a loop for 10 s keep every change (flock), and every written file validates.
- `--dry-run` writes nothing (directory snapshot before/after); `--json-progress` lines parse and end with `done`.
- Every written day file and script passes `contracts/validate.py`.

Player (S3, S4), with fixtures, a fake clock and mpv `--ao=null`:
- Ready derivation from `segments/`; migration of a fixture `player-schedule.json` (three `When` kinds).
- Soft: airs at a mix boundary in the window; over the music when no boundary; `missed` after the window;
  never cuts a mix. Hard: airs at `at` with the break-in; a late hard slot airs within 2 min of a restart.
- MANUAL: nothing airs except merge; AUTO: ready slots air; Enter airs in both and ignores news rules.
- News rules at airing time; expired segment never airs (fx-004).
- Keys and mouse: each key in 7.2 changes the day file as documented (headless key scripts), drag = move.
- Render: headless dump at 170x60 matches a golden file (SCHEDULE rows, glyphs, the now rule, one line per mix).
- Day rollover at 23:59:59 -> 00:00 switches files.

End-to-end (S5): `make station` with the stub voice and a fake clock running an hour in a minute: every clock
slot ends `aired`, `skipped` or `missed` with a reason; merge news still airs in MANUAL; `aired/` and the day
file agree.

## 11. Decisions for the user

1. **Mixes are long.** Music For Programming mixes run 60-90 min, so "air at the next track end" rarely
   happens inside a 15-min window. Proposed: a soft slot prefers a mix boundary in its window, else airs
   ducked over the music (no flash sting). Alternative: pause the mix for soft slots, or widen windows.
2. **:00 station id + time check** is one slot, `routine: time_check` (the time check names the station).
   Alternative: two slots (`station_id` at :00, `time_check` at :01).
3. **17:30** is one `retro` slot ("end of day"); the retro ends with the sign-off. Alternative: add a
   `closing` routine at 17:59.
4. **AUTO changes meaning**: only slots air; ready jingles outside slots wait. OK?
5. **Station hours** default 09:00-18:00, Mon-Fri (no clock slots at night or on weekends).
