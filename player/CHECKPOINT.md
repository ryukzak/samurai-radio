# Player: checkpoint C4 (cast: names on screen, the H swap)

This is on branch `track/cast-player`. It begins with a fast-forward merge of `track/cast-contract` (C1). After
that, only `player/` changed. Nothing was pushed or merged.

## Run it

```
cd /Users/samurai/src/samurai-radio-wt/cast-player/player && make demo-cast-player
```

The demo is silent and offline and takes about 15 s. It does four things:
1. Prints the header and the RUNDOWN for the contract's pending cast day: Monday 2027-01-11, Workday
   by_daypart, at 10:05.
2. Prints NOW while the fx-014 duet plays.
3. Presses `H` on 10:00 and prints what changed. A stand-in writer records the `plan` commands it was asked to run.
4. Runs all 16 cast tests.

## What was built

| Commit | What |
|---|---|
| `4b868df` | **Readers.** `src/cast.rs` reads `[station]` from config.toml. With no `[station]` table you get the default cast, Buster Hale (B, male) and Viola Brandt (G, female). It provides call, name, lead, next speaker, the duet label and the hosts text. Typed fields now cover: slot `speaker`, `cohost`, `speaker_pinned`, `handoff_to`; segment `speaker`, `voice`, `lines` (with line times); day program `hosts`, `host`; daypart `hosts`. Daypart also gets a flattened `extra`, so unknown fields survive a rewrite. Earlier, a daypart's `hosts` was lost on every player write. Program expansion writes `hosts` (and `host` if set) into the day program and dayparts. Studio jingles carry their speakers and lines. `Desk::swap_speaker` and `Desk::cycle_hosts` write `hosts` with toml_edit, format-preserving; a preset gets copied into a new `[[program]]`. |
| `79537c8` | **Screen.** Details below the table. |
| (this) | `make demo-cast-player`, this report. |

The screen commit (`79537c8`) adds:

**RUNDOWN rows**
- A speaker chip after the kind: `Buster`, or `Bus+Vio` for a duet.
- Tentative speakers are dim: empty or planned, not pinned, and not the target of a hand-off.
- A hand-off source ends with `→`, its target starts with `→`, and a pin shows as `•`.
- Each speaker has a colour: the lead amber, the second magenta.
- The picked row's second line starts with the speaker, for example "Viola Brandt · takes it from 09:45 (Buster)", "Buster Hale (chosen by you)", "(tentative)", "hand-off to 10:00 (Viola)".
- Daypart rules name their hosts when the program is by_daypart.
- The header shows "ON AIR: Workday · Morning show (Buster & Viola) · until 12:30".

**NOW**
- The position line names the speaker: "JINGLE · NEWS · Buster Hale · 0:07 / 0:18".
- For a duet it names whoever is speaking at that point in the line times: "Buster Hale, with Viola" changes to "Viola Brandt, with Buster".
- The rolling headline starts with the speaker's name: "BUSTER · ..." or "BUSTER & VIOLA · ...".

**Studio list**
- Rows show "Viola" or "Bus+Vio" before the title.
- The text pane says "read by Buster Hale & Viola Brandt" and shows each duet line as "BUSTER: ...".

**`H` on a RUNDOWN row** (section 9.3; also listed in the key row as "H host")

| Slot | What `H` does |
|---|---|
| Empty or planned | The next cast member takes the slot and it is pinned. A duet swaps lead and cohost. No writer runs. |
| Written (writing, voicing or ready) | Swaps and pins, then runs `plan --slot ID --regenerate` for the slot and for its hand-off neighbours that have a script. The LOG says "Buster will read 10:00; rewriting 10:00 and 09:45; no hand-off from 09:45 now (same speaker)". |
| Locked | Asks first: a second `H` swaps and rewrites; any other key keeps it. |
| Aired, skipped or missed | Refused. |

A hand-off always goes to the other host (contracts/validate.py rejects a same-speaker `handoff_to`). When a swap gives both ends of a hand-off the same speaker, `Desk::swap_speaker` clears `handoff_to` on the source, whichever end was swapped, and the LOG names it. A later swap back does not restore the link: the writer plans hand-offs, the player only drops them. Every `H` test now checks the day file against the cast rules in Rust and runs `contracts/validate.py` on it when python3 and jsonschema are installed.

**Dangling take** (section 6.3)
- `Ui::retake_dangling` runs every tick. It covers this case: a hand-off source was skipped or missed, and its target is voicing or ready, unlocked, and at least 3 minutes away.
- The target is regenerated once, and the LOG says "09:45 did not air: rewriting 10:00 so it thanks nobody".

**Programs picker**
- A "hosts" column: "Buster", "turns" or "by part".
- The plan shows a line like "hosts: Buster & Viola take turns, Buster first · H changes it".
- Dayparts show their hosts under by_daypart.
- `H` cycles one → alternate → by_daypart (by_daypart only for programs that have dayparts) and saves it to config.toml.

**Other**
- `[station]` is read again whenever config.toml changes.

## How it was tested (real output)

- `cargo test --locked`: lib 295 passed, and all 13 integration binaries pass. That includes the `golden_air` air-test golden, the pty tests and `studio`.
- `cargo clippy --locked --all-targets -- -D warnings`: clean. `cargo fmt --check`: clean.
- New tests in `src/ui/cast_tests.rs` (12) and `src/cast.rs` (4):
  - The cast day fixture survives a read-modify-write with every cast field intact. The strict segment reader accepts fx-013 and fx-014.
  - A 170x60 golden: `tests/snapshots/ui-cast-170x60.txt`.
  - A day with no speakers draws as before.
  - `H` on each state from the 9.3 table, checked against the day file and the recorded `plan` commands.
  - Duet NOW at 1 s, 9 s, 16.1 s (in the gap), 17 s and 21 s.
  - The dangling take, once, and not when the target is less than 3 minutes away.
  - The studio list and duet text.
  - Picker `H`: config.toml keeps the cast and the user's program.
- Snapshots that changed on purpose: `ui-slots-170x60` and `ui-program-170x60`. In each, only the key row changed, adding "H host".

Demo output (excerpt):

```
║ SAMURAI RADIO   ▶ MANUAL   ON AIR: Workday · Morning show (Buster & Viola) · until 12:30 ...
┃ ── Morning show 09:00–12:30 · Buster & Viola · news :15 :45 ─────────┃
┃ 09:00 ✓ ROUTINE·sign_on Bus+Vio aired · Good morning, Mo… aired 09:01┃
┃ 09:15 ✓ NEWS Viola aired · sansara: two merged PRs        aired 09:16┃
┃ 09:45 ● NEWS Buster → ready · codegen 0.9 released; sansara build g… ┃
┃▸10:00 ◐ ROUTINE·time_check → Viola voicing… ⠋ 900 s · Thanks, Buste… ┃
┃       Viola Brandt · takes it from 09:45 (Buster) · soft until 10:10…┃
┃ 10:15 · NEWS Buster empty                                            ┃
┃ 10:45 ○ NEWS •Buster planned · user: Buster reads this one           ┃
┃ ── Afternoon 13:30–17:00 · Viola · news :30 · weather 15:00 ─────────┃
┃ 17:30 · RETRO Bus+Vio empty · day retro                              ┃
NOW during the fx-014 duet at 0:17:
    JINGLE · RETRO · Buster Hale, with Viola · 0:17 / 0:25 ·…  █████░░░
   BUSTER & VIOLA · Well, Viola, that's the week! Twelve merges, a bran
H on 10:00 (voicing, Viola; 09:45 hands off to it):
  LOG: Buster will read 10:00; rewriting 10:00 and 09:45; no hand-off from 09:45 now (same speaker)
  day file: 10:00 speaker = buster, speaker_pinned = true; 09:45 handoff_to dropped
  contracts/validate.py on the day file: ok
  the writer was asked: radio-writer plan --slot 20270111-0945-news --json-progress --regenerate
  the writer was asked: radio-writer plan --slot 20270111-1000-routine-time_check --json-progress --regenerate
test result: ok. 17 passed; 0 failed
```

## Decisions and notes

1. **Pending fixtures were not moved.** Spec C4 says to move `contracts/fixtures/pending/*` (cast) into `fixtures/`. That would edit `contracts/`, which this track must not do, so the player tests read them from `pending/`. Proposal: move them in the merge commit, or in a contract follow-up, together with the validate.py count updates.
2. **`--keep-text` is not used.** On a locked slot, `H` asks and then fully rewrites. Re-voicing the same text with the new voice needs the writer's C2 `plan --keep-text` flag. The writer on master does not have it yet, so the player does not run it. Once C2 lands it is a one-line change in `ui/slots.rs::swap_speaker`.
3. **Until C2 merges, the writer ignores speakers.** An `H` regenerate still uses the old voice. Until C3 merges, the voice ignores `speaker`. Pinning and the screen work now.
4. **No `·` for a slot without a speaker.** Spec 9.1 shows `·` for that. Here the chip is simply left out, so today's day files, which have no speakers, look exactly as before.
5. **Shorter duet label in NOW.** Spec 9.2 proposed "Buster Hale & Viola Brandt · retro (Viola)", which is cut off in the 70-column NOW panel. I used "Viola Brandt, with Buster" instead; the person speaking now comes first.
6. **`host` in the day program is not resolved.** Program expansion writes `hosts` (default `one`) and `host` only when the program sets one; it does not fill in the cast lead. The header falls back to the lead. Since the presets all use `hosts = "one"` today, the header shows "(Buster)" for programs the player starts. Changing that is D1.
7. **Picker `H` copies a preset.** It copies the preset into a `[[program]]` with `hosts = ...`, the same way `S` does. It never writes daypart `hosts`; the writer on master rejects that field in config until C2.
8. **A pre-existing flaky test.** `studio_view::tests::the_wide_screen_at_170_by_60` fails for a few minutes before and after local midnight, because it uses the wall clock: "at 00:07 tomorrow (in…" is cut off. It also fails on master at 23:55, and passes otherwise.
