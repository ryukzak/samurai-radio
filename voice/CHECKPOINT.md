# Voice track: checkpoint V-a "Copy-through for the writer desk fields and the jingle times"

Branch `track/voice`: merge of `track/contracts` (Step 0 contracts), then `fbcc34d` (code +
tests), plus this report. The V2e report (config.toml, live reload) is in git history at `d4232b0`.

**Result:** the voice accepts scripts that carry the new optional fields: `title`, `draft`,
`origin`, `replaces`, `air_hint`, and `sources[]` items of type `ci` with `id`/`repo`. It copies
`title`, `draft`, `origin`, `replaces` and `air_hint` into the segment JSON as they are. It also
fills the two new optional segment times:
- `created_at` is the script's `created_at`, copied unchanged. This is when the text was
  generated. The player can show it as "25 min ago" when it is under 4 hours old.
- `voiced_at` is when the render finished (UTC, whole seconds).

The voice never reads `drafts/` or `inbox/`. `sources` stays out of the segment, because the
segment contract has no such field.

## 1. What was built

- `src/script.rs`: a new `Desk` struct holds the five desk fields. It is `#[serde(flatten)]` into
  both `Script` and `Segment`, and unset fields are skipped. `draft` and `air_hint` are kept as
  raw JSON values, so the voice never needs to know their shape. `Segment` also gains
  `created_at` and `voiced_at`, both optional.
- `src/render.rs`: `finish` fills in `created_at`, `voiced_at` and the desk fields.

## 2. How it was tested (real output)

- New test `render::desk_fields_and_times_copy_through_to_the_segment`: it runs fx-011 through
  the post-model pipeline with a synthetic voice. The test checks that each desk field and
  `created_at` match the script, that `sources` is absent and that `voiced_at` falls inside the
  test's run time. It then runs `validate.py` on the output: `1 files checked, 0 errors`.
- `segment_serializes_effect_only_when_set` now also checks that all seven new keys are absent
  when they are unset, so older segments come out as before.
- `every_fixture_script_parses` covers all 11 fixture scripts, fx-011 included.
- `make test`: 71 unit tests pass, plus 2 real-model tests. `cargo fmt` and
  `cargo clippy --release --all-targets -D warnings` are clean.
- A real-model render of fx-011 (26.6 s for 16.56 s of audio):

```
$ RADIO_HOME=<tmp> radio-voice render ../contracts/fixtures/scripts/fx-011-desk-v2.script.json --out-dir <tmp>/segments
15:38:19 voice: rendered fx-011-desk-v2 in 26.6 s: 16.56 s audio, -15.9 LUFS
{
  "v": 1, "id": "fx-011-desk-v2", "script_id": "fx-011-desk-v2", "kind": "breaking", "priority": 90,
  "expires_at": "2030-01-01T00:00:00Z",
  "created_at": "2026-12-18T14:41:30Z",
  "voiced_at": "2026-12-18T14:38:19Z",
  "audio": "fx-011-desk-v2.wav", "duration_seconds": 16.561, "loudness_lufs": -15.9,
  "transcript": "Flash from the wire room, folks! ... Back to the music!",
  "title": "codegen main is red",
  "draft": {"id": "d-1218-1433-codegen-red", "version": 2},
  "origin": "claude-polish",
  "replaces": "fx-011-desk-v1",
  "air_hint": {"at": "2026-12-18T15:00:00Z", "mode": "at"}
}
$ python3 contracts/validate.py <tmp>/segments
1 files checked, 0 errors
```

(The fixture's `created_at` is 14:41Z, which is later than the real `voiced_at`. That is because
the fixture time was written by hand.)

## 3. Decisions needed / notes

- None blocking. Inside `draft` and `air_hint`, keys come out in alphabetical order (serde_json
  map). The values are unchanged.
- Showing the relative or clock time is the player's job (track 1). From this change on, every
  new segment carries `created_at`.
- There is no new `make demo-*` target, because the change shows up in the segment JSON from any
  existing render demo.
