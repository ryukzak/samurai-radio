# Writer track: checkpoint C2 "cast: named speakers, hand-offs, duets"

Branch `track/cast-writer`. It merges `track/cast-contract` (C1: `contracts/cast.v1.schema.json`,
the additive script / segment / slots fields, `docs/cast-design.md`), then adds commits that
change only `writer/`. Nothing is pushed or merged. (P2's checkpoint:
`git show 5e4d053:writer/CHECKPOINT.md`.)

## Try it

```
cd writer && make demo-cast-writer           # ~10 s after the build, silent
cd writer && make demo-cast-writer ONLINE=1  # + one sign-off duet by the real signed-in claude
```

The demo uses a fake clock (Monday 11 Jan 2027, Europe/Amsterdam), a fake calendar (Standup
11:30-11:45), template words (no claude, no gh), a throwaway RADIO_HOME, `[writer] cast_emit =
true` and the fixture's `[station]` and "Cast workday" program (by_daypart: Morning show
alternate from Buster, Afternoon Viola, Wrap-up alternate). A stand-in player airs what is due.
It prints the day's speakers, a morning planned every 5 minutes, the rundown with speakers, the
words line by line, the persona and rundown blocks claude gets, an `H` swap stand-in, and
validate.

## What was built

- **`src/cast.rs`**: the cast.
  - `[station]` of config.toml (cast.v1): speakers (id, name, call, names.ru, voice, gender,
    style, speed), hosts, host, duets, handoff, handoff_max_gap_minutes, handoff_max_per_hour.
    It checks like the schema (unknown keys, id pattern, unique ids and names, gender, host is
    a speaker). A bad table is reported, and the default cast is used.
  - The default cast is built in: Buster Hale (B, male, excited) and Viola Brandt (G, female,
    warm, dry humor). `call` defaults to the first word of the name. With one speaker there
    are no duets and no hand-offs.
  - The persona block (design 5): who writes, the style, the co-host and their pronouns, and
    ru / es grammar for each team language (рад/рада, encantado/encantada, моя коллега Виола,
    mi compañero Buster). It forbids imitating real people.
  - Gendered template phrases, with both forms: hello, glad, colleague, colleague ready,
    hand-off and take, in ru and es.
- **`src/slots/speakers.rs`**: the rundown side.
  - `assign`, the pass from design 4.2:
    - Modes come from the day file's `program` (one, alternate, by_daypart with the daypart's
      host and hosts), or else from the station.
    - `prev` resets at the start of a program or a daypart.
    - Skipped and held slots do not count.
    - Final slots keep their speaker: written, aired, pinned, or named by a written hand-off.
    - Duet occasions get a `cohost`.
  - `handoff` checks the six rules of 6.1. Each failed rule has its own reason, and the reason
    goes into the prompt. The next talk slot must also be strictly later; a news and a welcome
    back at the same minute is not a hand-off.
  - `take_from` (6.2) and `names_self` (D6) decide whether the slot opens with a thank-you and
    whether the speaker says their name.
  - `context` builds the RUNDOWN block of 4.3: the previous and next talk slots, the blocks
    between them, HAND-OFF IN, HAND-OFF OUT and NAMING.
  - `speaker_at` and `stamp` cover scripts written outside `plan` (the watch, the desk, the
    intro, reminders, breaking news). When the cast is on, a script written to a spool's
    `scripts/` without a speaker gets the speaker the rundown gives its time.
- **`src/duet.rs`**: duets of 2 to 4 lines.
  - `Reply::Lines` is the `{"lines":[{speaker,text}],"title"}` shape. It has a JSON schema for
    the constrained local model and is mapped in llm-serve. Duets use their own system prompt.
  - `check` requires 2 to 4 lines, known speakers, alternating speakers with the lead first,
    spoken text, the length, and the required words.
  - The prompt asks for the required words and the co-host's manner.
  - A bad reply gets one retry, then the template. The template has 2 lines: the facts
    verbatim, and the co-host's answer with a gendered phrase in the first team language.
- **`Gen` (news.rs)**:
  - `preamble` (persona plus rundown) goes before every prompt, for every backend: claude and
    local alike.
  - `duet` switches `text()` to lines, and the lines land in `lines_out`.
- **`plan` (slots/plan.rs)**, when `[writer] cast_emit = true`:
  - The cast pass runs inside the same locked write as the rundown refresh, and again on the
    "planned" write. A roundup with 3 or more stories becomes a duet there.
  - Per slot, plan builds the speaker's persona plus the rundown block, and duets get lines.
  - For templates, the slot may open with the take ("Thank you, Viola!") and the speaker says
    their name on sign-on and station ids. A single-voice sign-on also gets a gendered hello in
    the first team language.
  - The hand-off sentence comes last, before the team-language phrase. In a template it
    replaces "Now, back to the music!". A model that leaves it out gets the template's
    sentence, so `handoff_to` is set only together with the sentence.
  - Scripts carry `speaker`, `voice` and `lines` (each line with its voice).
  - The day file's `program` carries the resolved `hosts` / `host` and the daypart `hosts`.
  - `plan --slot ID --regenerate --keep-text` is the swap of a user-edited slot: same words,
    new speaker and voice, and a duet's lines follow the new lead and co-host.
- **Programs**: a daypart `hosts` key (one | alternate), checked. The key docs now describe
  hosts and host. Hashes do not change when the key is absent.
- **Rundown view**: a speaker column appears when the day has speakers: `Buster`, `Bus+Vio`,
  `•` for pinned, `→` for hand-offs.
- **Watch**: the words are written in the persona of the speaker who reads them at that time.
  One-off slots (breaking news, reminders) take their script's speaker.
- **`[writer] cast_emit`** (default false) is in the settings descriptor and the TUI form.
  When it is off, nothing changes: no new fields and no persona. The cast-off test checks this.

## How it was tested (real output)

- `cargo test`: all suites pass, 0 failed. New tests:
  - lib (unit) tests for cast, duet and speakers:
    - alternate, one and skips
    - by_daypart reset
    - station mode, duets off, a removed speaker
    - each hand-off rule broken alone
    - takes
    - the fixture day reproduced by the pass
    - claude and local both get the preamble and the duet lines
  - `tests/cast.rs`, 14 tests through the binary:
    - a fake-clock morning: alternation, hand-off sentence if and only if `handoff_to` is set,
      gap of 20 minutes or less, never from the reminder, never across lunch, at most 2 per
      hour, the take
    - by_daypart for the whole day
    - cast off writes no new fields
    - claude duet lines
    - a bad duet retried once, then the template
    - a claude reply missing the hand-off gets one appended
    - `--keep-text`
    - a roundup of 3 or more stories is a duet
    - one speaker
    - spool scripts stamped with a speaker
    - the fixture day file survives a rewrite
    - goldens in `tests/golden/cast/`: persona per speaker, phrases per speaker per language,
      and the rundown block of the fixture's 10:00
  - Goldens were updated deliberately: only the new `tests/golden/cast/*` files.
    `tests/watch.rs` now expects 19 flat descriptor keys (+ cast_emit).
- `make test`: `validate.py` reports 0 errors on every test home, including
  `target/test-cast/*`. Python 3.12 with the TOML checks:
  `validate.py target/test-cast/*/state target/test-cast/*/scripts` → "46 files checked, 0 errors".
- `make demo-cast-writer` → "16 files checked, 0 errors". The rundown it prints:
  ```
  09:00  sign-on              Bus+Vio       aired
  09:15  news                 Viola         aired     codegen 0.9 is out the door
  09:45  news                 Buster →      aired     sansara: the build is green again
  10:00  station id + time    → Viola       aired
  10:45  news                 Viola →       aired
  11:00  station id + time    → Buster      aired     ("Thank you, Viola! Buster Hale here. ...")
  11:15  news                 Viola →       aired     ("... And now, over to Buster with a reminder!")
  11:25  meeting reminder     → Buster      aired
  ```
- ONLINE=1 with the real claude, sign-off duet, origin claude, 3 lines:
  "buster: Well, Viola, the clock says six ... / viola: It surely was, Buster ... / buster: So
  pull up a chair ...". The lines passed the check.
- The local model (qwen3-4b, already on disk; nothing downloaded):
  - Sign-on duet: "buster: Good morning, folks! This is Buster Hale ... / viola: Oh, Buster,
    you're always so lively ... half past eleven, we've got Standup!"
  - The first try left out "Standup". The template aired instead, which is how I found that
    the duet prompt needed the required words.
  - A news slot with a hand-off ended with "Viola, you're on the air in fifteen minutes!", and
    `handoff_to` was set.

## Decisions needed

- **D1-D6 of docs/cast-design.md 12** still stand: preset hosts, the names, the duet
  occasions, the hand-off limits, the `H` key and self-naming. This branch implements the
  proposals.
- **Default of `cast_emit`.** It stays false until C3 (voice) and C4 (player) are on master. Then
  a one-line follow-up flips it. Until then, the player shows no speakers and the voice reads
  every script in its default voice.
- **The hand-off replaces "Now, back to the music!"** in templates ("... green again. ... And
  now, over to Viola with the time!"). Music still plays between the two slots. OK?
- **Takes depend on the writing order.** The 10:00 time check is written 45 minutes ahead,
  often before the 09:45 news decides to hand off to it. It then airs without "Thank you,
  Buster!" (design 6.2 says "may"). Options:
  - Accept it (current).
  - Re-write B when A hands off to it and B is not voiced yet.
- **Small-model phrase.** Qwen3-4B once ended a news with "Я рад, Бастер Хейл!": the grammar
  examples in the persona pull it into the team phrase. It is harmless and grammatical. Should
  the ru/es grammar lines be dropped for the local backend?

## Notes for C3 / C4

- Scripts: `speaker`, `voice`, and `lines[]` (each line `{speaker, text, voice}`). `text` is
  the lines joined with "\n\n". A single-voice script has no `lines`.
- Day file:
  - Slots carry `speaker` and `cohost`, plus `handoff_to` on the source slot.
  - The writer never touches `speaker_pinned` slots.
  - `program.hosts` / `program.host` and the daypart `hosts` are filled when the cast is on.
- The writer flag C4 needs for a locked slot is `plan --slot ID --regenerate --keep-text`.
