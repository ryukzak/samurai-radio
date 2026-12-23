# Cast: named speakers, duets and hand-offs

Status: design for review (C1, branch `track/cast-contract`). Contract: `contracts/cast.v1.schema.json` (new),
additive fields in `script.v1`, `segment.v1`, `slots.v1`; contracts/README.md "Cast". Builds on the RUNDOWN
(`docs/rundown-design.md`): programs, dayparts, slots.

User's asks (2026-12-19): "Writer -- should know slots schedule and sex of the speaker. Also -- it will be nice
if speakers will have names and can pass microphone to each other." Then: names chosen by us (original names,
never a real or famous person's), "start cast after programs merged".

## 1. In one paragraph

The station gets a **cast**: two hosts with stage names (the user's choice), a voice reference each, a gender and a
persona. **Hattori Hanzō** (voice C, male) is the excited, high-energy one; **Gogo Yubari** (voice G, female) is
warm and husky, with dry humor. The writer's planner knows the whole rundown: for every slot it sees the slots
before and after it, who reads them and when. It **assigns a speaker per slot** from the program's `hosts` mode
(one, alternate, by_daypart), writes in that speaker's **persona and gender** (also in the ru/es phrases), and
when the next talk slot is soon and read by the other host, it may **pass the microphone** ("...and now, over to
Gogo with the time!"); the next jingle may open by taking it ("Thank you, Hanzō!"). Sign-on, sign-off, the day
and week retros and big roundups become **duets**: 2 to 4 lines, both voices. The voice renders each line with
its speaker's reference and joins them with natural gaps into one segment. The player shows the speaker's name
in the RUNDOWN rows and in NOW, and **`H` swaps the speaker** of the selected slot.

## 2. Terms

| Term | Meaning |
|---|---|
| speaker | One `[[station.speakers]]` entry: `id`, `name`, `call`, `voice`, `gender`, `style`. |
| host | The speaker a program or daypart gives the single-voice jingles to (`host`). |
| hosts mode | `one`, `alternate`, `by_daypart`, `random` (program); `one`, `alternate`, `random` (daypart); `one`, `alternate` (station). |
| talk slot | A slot that will air talk: state not `skipped` / `missed`, not held by a block. |
| duet | A two-voice jingle: `lines` (2 to 4), the slot has `speaker` (lead) + `cohost`. |
| hand-off | The last sentence of a jingle passes the microphone to the next talk slot's speaker by `call` name; the slot gets `handoff_to`. |
| take | The next jingle's opening that thanks the previous host ("Thank you, Hanzō!"). |
| final speaker | A slot's speaker no longer changes by itself: its script is written (state writing and later), it aired, or it is pinned. |

## 3. Config

### 3.1 The cast: `[station]` (`cast.v1.schema.json`)

```toml
[station]
hosts = "alternate"          # who speaks when no program is on air: one | alternate (default alternate)
host = "kenta"               # lead for hosts = one; first speaker of the day for alternate (default: first speaker)
duets = ["sign_on", "sign_off", "retro", "roundup"]   # default all four; [] = never
handoff = true               # default true
handoff_max_gap_minutes = 20 # the next talk slot must be due within this (default 20)
handoff_max_per_hour = 2     # default 2

[[station.speakers]]
id = "kenta"                 # stable id in slots, scripts, segments; never on air
name = "Hattori Hanzō"      # on-air name (a stage name)
call = "Hanzō"               # how the other host addresses him (default: first word of name)
names = { ru = "Хаттори Хандзо" }  # the name inside ru phrases (absent: name)
voice = "C"                  # voice/ref/station-C.wav + .txt
gender = "male"
style = "Excited, high-energy newsreel barker, a grinning showman; quick patter, big exclamations, loves a drumroll. A samurai-style stage name on a 1930s-style radio show."
speed = 1.08                 # optional, else [voice] speed

[[station.speakers]]
id = "kaede"
name = "Gogo Yubari"
call = "Gogo"
names = { ru = "Гого Юбари" }
voice = "G"
gender = "female"
style = "Warm, husky late-evening voice with dry humor; teases Hanzō gently, never shouts. A samurai-style stage name on a 1930s-style radio show."
speed = 1.0
```

No `[station]` table, or no `speakers`: the default cast above (both tracks ship it built in; `call`, `names`,
`style`, `speed` as shown). The first speaker is the lead. 1 to 8 speakers; ids and names unique. With one
speaker there are no duets and no hand-offs (validate: `duets` must be `[]` then). A speaker whose `voice` has
no reference file: the voice reports it (worker status `last_failure`) and renders with its default voice; the
TUI settings form lists only the refs that exist (`radio-voice settings --schema`).

Naming rule: the default names are the user's chosen stage names (2026-12-22); the VOICES stay original,
never a cloned real person's or character's voice. The TUI settings form does not check names (it cannot).

### 3.2 Names and old ids (2026-12-21)

The default hosts are **Hattori Hanzō** (`kenta`, "Hanzō", ru "Хаттори Хандзо", male, voice C, speed 1.08, the
excited grinning showman) and **Gogo Yubari** (`kaede`, "Gogo", ru "Гого Юбари", female, voice G, warm, husky,
dry humor): samurai-style stage names on a 1930s-style radio show, chosen by the user (2026-12-22; before that
Kenta Ikazuchi and Kaede Yūgure under the same ids). The voices are original, never cloned.

- **Written vs spoken.** `name` keeps the macron ("Hanzō"); the player shows it. Every name the writer puts into
  a prompt or a script is the plain spelling, "Hattori Hanzo" (`cast::spoken_name` folds Latin macron vowels; the
  call name and the style too: "Hanzo"), so the TTS never meets "ō". The voice folds macron vowels too before rendering (`text::normalize`), in case a
  model writes them anyway.
- **Honorific.** The writer's hand-off template now and then (about one in three, fixed per target slot) says
  "over to Gogo-san"; the persona block lets the model do the same, "not every time". Only the built-in hosts
  get it; a user's own cast never does.
- **Old ids.** The first default cast was `buster` (Buster Hale) and `viola` (Viola Brandt). Every track reads
  `buster` as `kenta` and `viola` as `kaede` wherever an id is read (`[station] host`, program and daypart
  `host`, slot `speaker`/`cohost`, script and segment `speaker`/`lines[].speaker`) and writes only the new ids:
  the writer's assignment pass rewrites a day file's old ids, the voice writes segments with the new ids, the
  player's `H` writes the new ids. A `[[station.speakers]]` list that defines `buster` or `viola` itself keeps
  them (the user's own names); the alias applies only when the cast has no speaker of that id.

Only a human (or the TUI settings form, format-preserving, like every config edit) writes `[station]`. Every
program re-reads `config.toml` once a second, as today; a changed cast applies to slots whose speaker is not
final yet (section 4.4).

### 3.2 Programs: `hosts` and `host`

Already in slots v1 (stored since the programs step); now they act. `host` is a speaker id.

| Key | Where | Values (default) | Meaning |
|---|---|---|---|
| `hosts` | program | one, alternate, by_daypart (one) | one: `host` reads every single-voice jingle. alternate: they take turns in rundown order. by_daypart: each daypart's own `host` / `hosts`. random: each single-voice slot's speaker drawn at random (any order, repeats allowed), seeded by program name + `started_at` and the slot id: the same run always gives the same sequence (a re-plan never reshuffles), a new run another. |
| `hosts` | daypart | one, alternate, random (one) | Only with program `hosts = by_daypart`: one = the daypart's `host`; alternate = turns inside the daypart, starting with its `host`; random = drawn as above. |
| `host` | program, daypart | speaker id (station `host`, else the first speaker) | The one host, or the one who starts the turns. |

Time outside every daypart, and dayparts with no `host`, use the program's `host` and mode (`one`). The day
file's `program` carries the resolved `hosts`, `host` and per-daypart `host`/`hosts` for the header.

Example (fixture `contracts/fixtures/config/cast.toml`): Workday by_daypart: Morning show alternate from Hanzō,
Lunch quiet, Afternoon Gogo alone, Wrap-up alternate from Hanzō. Whether the built-in presets change their
default (today `hosts = "one"`) is decision D1.

## 4. Speaker assignment (writer, `radio-writer plan`)

The writer owns assignment. The player never assigns; it only shows and pins (section 9).

### 4.1 When it runs

On every `plan` run (and on a program start / re-expansion, which the writer does in its next run), as a pass
over the whole day file before filling slots, inside the usual locked read-modify-write (milliseconds; no LLM).
It sets `speaker` (and `cohost` for duets) on every slot whose speaker is not final. The RUNDOWN therefore
shows a speaker for the whole day, tentative (dim) until final. A day file the player created shows no speakers
until the writer's next pass (the row shows `·`).

### 4.2 The rule

Walk the day's slots in `at` order (`id` breaks ties), skipping slots that are not talk (skipped, missed, held
by a meeting or quiet block). Keep `prev` = the speaker of the last talk slot walked (for a duet: its lead).

1. Final slot (script written, aired, or `speaker_pinned`): keep its speaker; `prev` = it.
2. Otherwise find the mode for the slot's time: the program's (or its daypart's, with by_daypart), else the
   station's `hosts`/`host` (no program on air, one-offs outside the program).
3. `one`: speaker = the host.
   `alternate`: speaker = the cast member after `prev` in cast order (two speakers: the other one). At the start
   of a program, of an alternate daypart, or of the day, `prev` is reset so the first slot gets the `host`.
4. Duet occasions (section 7, enabled in `[station] duets`, 2+ speakers): speaker = the rule's choice (the lead),
   `cohost` = the next cast member after it.
5. Kinds: breaking and merge news follow the rule like any slot (they are hard; the writer assigns at
   creation from the slots before them). A calendar reminder / meeting_before / meeting_after: the rule too, so
   a meeting's before and after are often read by different hosts; meeting_after may then take the hand-off
   back ("Welcome back! Gogo here...").

Skips do not reshuffle final speakers. Non-final slots after a skip are recomputed on the next pass, so the
turns stay even; a written slot never changes speaker by itself (its text names it). Two talks in a row by the
same host can happen (a pinned slot, a final slot after a skip); that is fine ("Hanzō again, folks!").

### 4.3 What the planner tells the LLM

The per-slot prompt gets a **rundown context** block, from the day file (no new files):

```
RUNDOWN (local times):
  09:45  news            Hattori Hanzo   aired  "codegen 0.9 released"        <- previous talk
> 10:00  time check      Gogo Yubari     (you)  soft, airs 10:00-10:10
  10:15  news            Hattori Hanzo   planned                              <- next talk, in 15 min
  10:30  MEETING Standup (silence until 10:45)
HAND-OFF IN: Hattori Hanzo passed the microphone to you ("over to Gogo with the time").
HAND-OFF OUT: allowed: the next talk is Hattori Hanzo in 15 min. End with one short sentence passing to "Hanzo".
```

Plus the persona block (section 5). The template fallback (no LLM, `--no-llm`, timeout) uses the same facts:
fixed take and hand-off phrases per speaker and language (section 6.3).

### 4.4 Cast changes

A speaker removed from config: non-final slots are reassigned on the next pass; final ones keep the id (the
player shows the bare id). A changed `voice` applies to scripts written after the change (the writer resolves
`voice` when it writes). A changed `hosts`/`host` in a program changes the program hash and re-expands as today;
the assignment pass then recomputes non-final slots.

## 5. Persona and gender in prompts

The writer adds a persona block to every generation and polish prompt (slot fills, desk drafts with a speaker,
the polish (ask line)):

```
You are writing for HATTORI HANZO, a male 1930s mid-Atlantic radio announcer on Samurai Radio.
Persona: Excited, high-energy newsreel barker; quick patter, big exclamations, loves a drumroll.
Write in his voice, first person. He refers to himself as "Hattori Hanzo" / "your announcer, Hanzo".
His co-host is GOGO YUBARI (female), called "Gogo".
Grammar: in Russian phrases use masculine forms for him (я рад, я был готов) and feminine for Gogo
(Гого рассказала); in Spanish masculine for him (encantado, listo) and feminine for Gogo (mi compañera Gogo).
Never imitate any real person or character. Keep the facts verbatim.
```

Rules:

- **Self-references** follow the speaker's gender in every language: ru past tense and short adjectives
  (рад/рада, готов/готова, был/была), es adjectives and participles (encantado/encantada, listo/lista,
  cansado/cansada). English needs no change except pronouns when the co-host talks about them.
- **About the other host**: the co-host's gender ("my colleague Gogo... she", "mi compañera Gogo",
  "моя коллега Гого" / "мой коллега Хандзо").
- **Names in ru phrases** come from `names.ru` (Cyrillic for the TTS), es uses `name`. `call` is used in
  hand-offs and takes; inside a ru phrase it is the word of `names.ru` that stands where `call` stands in
  `name` ("Hattori Hanzō" called "Hanzō" -> "Хандзо"), else its first word.
- **Sign-on and station ids** name the speaker: "This is Hattori Hanzo on Samurai Radio." A routine time check
  does not need the name every time (the prompt says: name yourself at most once per hour, the writer counts
  from the day file's aired slots).
- **Templates** (no LLM): every phrase that has a gendered form has both variants, picked by the speaker's
  gender; the template tests (section 11) check both genders in both languages.
- The `style` text is the only persona input; we never describe or name a real voice or person.

## 6. Hand-off rules (passing the microphone)

### 6.1 When slot A may end with a hand-off to slot B

All of these:

1. `[station] handoff = true`, 2+ speakers.
2. B is the next talk slot after A in the day file (no talk slot between them), and B's speaker (final or
   tentative, after the assignment pass) is not A's speaker.
3. B is due soon: B's `at` minus A's `at` is at most `handoff_max_gap_minutes` (20), and no meeting or quiet
   block starts between them.
4. B will likely air: B's policy is `always`, or B is already planned with sources, or B is hard (reminder,
   meeting_before). A news slot with `if_news` and nothing planned yet gets no hand-off.
5. A is not a sign_off, not breaking news, not a meeting_before (the meeting comes next, not a host), and
   not a duet (a duet already has both voices).
6. Fewer than `handoff_max_per_hour` (2) hand-offs already planned in A's clock hour.

Then the writer writes A's last sentence as the hand-off ("And now, over to Gogo with the time!"; ru: "А
теперь слово Гого!"; es: "¡Y ahora, con ustedes, Gogo!") and sets A's `handoff_to = B.id`. B's speaker
becomes final at that moment (the writer pins nothing, but treats B as final in later passes because A's
text names B's speaker; only a user swap changes it, section 9.3).

### 6.1a The next reader (no hand-off)

When A gets no hand-off because B is not due soon (rule 3's gap) or the hour has its hand-offs (rule 6), and
rules 1, 2 (another speaker), 4 and 5 hold, and B is the news, a time check or the weather within two hours,
the prompt's RUNDOWN gets a NEXT READER line: B's time, what it is, and its reader's call name. The model may
add one short sentence ("My colleague Gogo-san brings you the news at half past three."), often not; a
template adds it about one time in two (fixed per slot). Nothing is recorded: B's speaker is not made final
(in random mode the sequence is fixed for the run anyway); a later swap of B may leave A's mention stale.

### 6.2 The take

When B is written and some slot A has `handoff_to = B.id`, B may open by taking it ("Thank you, Hanzō!" /
"Спасибо, Хандзо!" / "¡Gracias, Hanzō!"), one short phrase, not every time (the prompt says "may"; the
template does it when A aired within `handoff_max_gap_minutes` or is still ahead of B and ready).

### 6.3 When things move

- A is skipped or missed (talk cap, late, the user) and B is ready, not aired, and at least 3 minutes away:
  the player asks for B again (`plan --slot B --regenerate`) so B does not thank a host nobody heard. Less
  than 3 minutes: B airs as is (a stray "thank you" beats silence).
- A airs but B is skipped or missed: A's hand-off dangled; nothing to do (it has aired). The talk cap prefers
  to drop a slot that is not a hand-off target (section 6.4).
- The user moves A or B so the rule in 6.1 no longer holds: the player clears nothing by itself; the card shows
  "hand-off to 10:00 (Gogo)" so the user can regenerate (R) if they care.

### 6.4 Talk cap

The talk cap (rundown P6.4) drops the lowest-priority talk first; among equal priority it drops a slot that is
neither a hand-off source nor target first.

## 7. Duets (two voices in one jingle)

### 7.1 When

`[station] duets` occasions, with 2+ speakers:

| Occasion | Slots | Typical length |
|---|---|---|
| `sign_on` | routine sign_on | 3-4 lines, ~25 s |
| `sign_off` | routine sign_off | 2-3 lines, ~15 s |
| `retro` | kind retro (day and week) | 4 lines, ~35 s |
| `roundup` | news with `news_style = "roundup"` and 3+ stories | 3-4 lines, ~45 s |

Everything else is single-voice. A duet never hands off (6.1 rule 5), so the slot after a duet never opens with a take.

### 7.2 Shape

- 2 to 4 lines (schema `maxItems: 4`), each line one speaker, the speakers alternate, the lead (slot `speaker`)
  speaks first. Each line at most ~2 sentences; lines are banter around the facts, the facts survive verbatim.
- `text` = the lines' texts joined with a blank line (the transcript, and the fallback for a reader that does
  not know `lines`). `speaker` = the lead; every line has `speaker` and the resolved `voice`.
- Talk cap: a duet's `seconds` is its whole length (one segment).
- Template fallback: fixed duet templates per occasion (2 lines), filled with the same facts.
- The LLM returns JSON `{"lines":[{"speaker":"kenta","text":"..."},...]}`; the writer checks 2-4 lines,
  known speakers, alternation, lead first; otherwise it retries once, then uses the template.

## 8. Voice: rendering speakers and lines

- **Single voice**: the reference = script `voice`, else the speaker's `voice` from `config.toml [station]`,
  else the voice's `voice` setting (today's default B). Speed = the speaker's `speed`, else `[voice] speed`.
  No speaker at all: exactly as today.
- **Lines**: render each line with its own reference (same lookup, per line), sequentially (one model in
  memory, two cached reference prompts: B and G are each under 15 s, inside the clone model's cache budget).
  Normalize each line to the same loudness first, so the voices match, then join with gaps: 0.35 s between
  speakers (+-0.1 s, deterministic from the script id), 0.6 s where a line ends with "...". Trim each line's
  leading/trailing silence before joining. Then the usual chain (final loudness, effect or `am_1930s` flag)
  on the whole, one segment, one audio file.
- The segment copies `speaker`, `voice` and `lines`, and adds each line's `start_seconds` / `end_seconds`
  (after the trim and gaps) so the player can show who is speaking.
- A failure on one line fails the whole segment (worker `last_failure`: "line 3 (kaede): ..."); no partial duet
  airs. Retries as today.
- Speed budget: a 4-line duet renders about as long as the same text single-voiced (one more reference warm-up
  the first time). The voice status shows "voicing duet 2/4 lines".

## 9. Player: names on screen and the swap key

### 9.1 RUNDOWN rows

A speaker column (8 wide) after the kind: the speaker's `call` ("Hanzō", "Gogo"); a duet "Han+Gog";
tentative (not final) speakers dim; no speaker `·`. A hand-off source row ends with `→` ("Hanzō →"), its
target starts with `→`; a pinned speaker has a `•`.

```
 09:45  news         Hanzō →   ready    codegen 0.9 released; sansara build green
 10:00  time check → Gogo      voicing  Thanks, Hanzō: ten o'clock
 10:15  news         Hanzō     ·empty
 10:45  news         •Hanzō    planned  user: Hanzō reads this one
 17:30  retro        Han+Gog    ·empty   day retro
```

Header with a program: "ON AIR: Workday · Morning show (Hanzō & Gogo) · until 12:30"; a by_daypart
daypart with one host shows just that name.

### 9.2 NOW

While a jingle plays: "▶ ON AIR · Gogo Yubari · time check" (full `name`). During a duet the name follows the
segment's line times: "▶ ON AIR · Hattori Hanzō & Gogo Yubari · retro (Gogo)" with the current speaker in the
brackets. Segments without `speaker` show as today.

### 9.3 Swap: `H` (RUNDOWN focused, and `[Speaker ▾]` in the slot card)

`H` is free in the player today (checked against the key map). On the selected slot:

| Slot | What `H` does |
|---|---|
| empty / planned (no script) | speaker = the next cast member (two: the other one); duet: lead and cohost swap. Sets `speaker_pinned = true`. Writer fills it later as that speaker. |
| writing / voicing / ready (a script, not aired, not locked) | as above, then regenerates it (`plan --slot ID --regenerate`); the old segment stays ready until the new one is voiced (existing rule). Also regenerates, if not aired, the slot with `handoff_to = ID` and the slot `ID.handoff_to` (their texts name the old speaker). The status line says "Gogo will read 10:00; rewriting it and 09:45". |
| locked (user-edited text) | asks "the text was edited by you; rewrite it in Gogo's voice? [y/N]"; N = only the voice changes: the player asks for a re-voice of the same text (`plan --slot ID --regenerate --keep-text`, a writer flag in C2 that copies the text and changes `speaker`/`voice`). |
| aired / skipped / missed | refuses: "already aired" / no-op. |

With more than two speakers `H` cycles through the cast. There is no unpin: a pinned slot stays pinned (the
card shows "speaker chosen by you").

The player writes `speaker`, `cohost`, `speaker_pinned` (its own fields per the ownership table, added there)
in the usual locked read-modify-write; the writer never changes a pinned slot's speaker.

## 10. Rollout and milestones

Strict readers (`additionalProperties: false`) reject the new fields, so readers go first:

| Step | Track | What | Demo |
|---|---|---|---|
| C1 | contract | this doc, cast.v1, additive fields, fixtures, validate + selftest | `python3 contracts/validate.py && python3 contracts/selftest.py` |
| C2 | writer | read `[station]` (defaults built in); accept and keep the new slot/program fields; assignment pass; persona + gender prompts and templates; hand-offs and takes; duets (JSON lines); `--keep-text`. Emits the new script fields only when `[writer] cast_emit = true` (default false until C3 and C4 are on master; then the default flips in a one-line follow-up) | `make demo-cast-writer` (`--no-llm` and one live Claude fill; prints the rundown with speakers and the scripts) |
| C3 | voice | accept `speaker`/`voice`/`lines`; per-speaker reference and speed; line render + join + line times; copy into the segment | `make demo-cast-voice` (renders fx-014 as a duet; silent mode prints line times) |
| C4 | player | accept the fields (segment, day file); speaker column, NOW name, header; `H` swap + regenerate of neighbours; 6.3 regenerate of a dangling take; move the pending cast fixtures into `fixtures/` with the test-count updates | `make demo-cast-player` (`--ao=null`, headless key script: H on 10:00) |
| C5 | all | end-to-end: a Workday morning with x60 clock, stub voice: alternation, one hand-off + take, a duet sign-on, an H swap | `make demo-cast-day` |

C2, C3 and C4 can run in parallel after C1 (each reads only fixtures); C2's emit flag is the only ordering.

## 11. Test plan

Contract (C1, done): `validate.py` on all fixtures (44 files with a TOML reader, 0 errors); `selftest.py`
breaks each new rule (25 cast cases: cohost = speaker, cohost / pinned / handoff without speaker, handoff to a
missing / earlier / same-speaker slot, bad speaker id, duplicate speaker id / name, no gender, other gender,
bad voice ref, unknown host, duets with one speaker, unknown duet, program host unknown, daypart hosts without
by_daypart, 1 line, 5 lines, text not the joined lines, one speaker in lines, lead not first, line times out of
order, a line past the audio, transcript not joined) and all are caught.

Writer (C2), unit tests against `fixtures/pending/state/slots-2027-01-11.json` and `fixtures/config/cast.toml`:

- Assignment: one / alternate / by_daypart (with an alternate daypart) give the fixture's speakers; reset at the
  daypart start; skipped and held slots do not count; final and pinned slots never change; a removed speaker
  reassigns only non-final slots; one speaker = no duets, no hand-offs.
- Default cast when `[station]` is absent; `call` default = the first word.
- Hand-off: each rule of 6.1 has a test that breaks only it (gap 21 min, a block between, if_news unplanned,
  same speaker, sign_off, the per-hour limit); `handoff_to` is set only with the hand-off sentence.
- Take: B opens with the take only when A has `handoff_to = B`.
- Prompts (golden): the persona block for Hanzō and for Gogo; the rundown context block for the fixture's
  10:00 slot.
- Gender (templates, no LLM): ru and es self-references in both genders (рад/рада, encantado/encantada), the
  co-host phrases; a golden per speaker per language.
- Duets: occasions on/off from `[station] duets`; JSON lines checked (2-4, alternation, lead first, known
  speakers), bad JSON -> one retry -> template; `text` = joined lines; validate.py passes on the output.
- Keep/accept: a day file with every new field survives a read-modify-write unchanged.

Voice (C3): per-speaker reference lookup order (script voice, config, default); a 4-line duet renders one file
with line times in order and inside the duration; a missing ref falls back and reports; a failed line fails the
segment; the stub voice path for tests (no model) produces the same JSON shape; segment validates.

Player (C4): rows and NOW golden screens (170 x 60) for the fixture day; duet NOW switches name at the line
times (fake clock); `H` on each state of the 9.3 table changes the day file as documented and spawns the right
`plan` commands (recorded, not run); 6.3 regenerate on a skipped hand-off source; strict readers accept all new
fields; the pending cast fixtures move into `fixtures/`, counts updated.

End-to-end (C5): `make demo-cast-day`, silent (`--ao=null`), x60 clock, stub voice, `--no-llm` writer: the
Morning show airs Hanzō/Gogo alternately, the 09:45 news ends "over to Gogo", 10:00 opens "Thank you,
Hanzō", the sign-on is a duet, an `H` swap rewrites the slot and its neighbour; every file validates.

## 12. Decisions for the user

- **D1. Preset defaults.** Today all four presets have `hosts = "one"` (only Hanzō speaks single-voice jingles;
  Gogo only in duets). Proposal: `focus-2h`, `half-day-4h`, `long-6h` -> `alternate`; Workday -> `by_daypart`
  with Morning show alternate from Hanzō, Afternoon Gogo, Wrap-up alternate from Hanzō (the fixture
  `cast.toml` program). Changing the presets changes `fixtures/config/programs.toml` and both tracks' built-ins
  in one merge (C2 + C4), so it waits for your yes.
- **D2. Names.** Decided 2026-12-21: Kenta Ikazuchi (C) and Kaede Yūgure (G), samurai-style names on a
  1930s-style show, replacing Buster Hale and Viola Brandt (section 3.2). Changed 2026-12-22 by the user:
  Hattori Hanzō (C) and Gogo Yubari (G), the same ids `kenta` and `kaede`.
- **D3. Duet occasions.** sign-on, sign-off, retros, big roundups (default). Also meeting_after ("welcome back"
  by both)? Proposal: no, keep it short.
- **D4. Hand-off frequency.** At most 2 per hour, only within 20 minutes. More or fewer?
- **D5. Swap key.** `H` on a RUNDOWN row (free today). OK?
- **D6. Self-naming.** A host names themself at sign-on, station ids and at most once an hour otherwise. OK?
