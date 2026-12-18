# Contracts v1

- `script.v1.schema.json` — writer → voice, `scripts/<id>.script.json`
- `segment.v1.schema.json` — voice → player, `segments/<id>.segment.json` + `segments/<audio>`
- `aired.v1.schema.json` — player → writer, `aired/<id>.aired.json`

`fixtures/` holds samples for standalone tests. `fx-004-expired` has `expires_at` in the past and
must never air. Fixture audio is placeholder macOS `say` output, not the station voice.

Validate: `python3 contracts/validate.py [DIR ...]` (needs `jsonschema`).
A contract change needs the user's approval and bumps `v`.

Reserved, not contracts: `state/` holds each track's private state (`state/player.json`, `state/player-schedule.json`, `state/writer/`); `cache/` likewise. A track writes only its own entries there.

## Jingle kinds (v1, additive)

| kind | What it is | `routine` / `covers` | Typical priority | Typical sting | When it airs |
|---|---|---|---|---|---|
| `routine` | Station furniture | `routine`: intro, closing, station_id, weather, time_check | 20 | chime | Fixed moments: intro at start, closing at the end of the day, station id and time checks now and then, weather a few times a day |
| `news` | One or a few fresh items | | 50 | chime | Between tracks, within the gap and hourly cap |
| `breaking` | Urgent news | | 90 | flash | First; may skip the minimum gap (player setting) |
| `retro` | A look back at a day or week | `covers`: from, to, label | 30 | chime | End of day / end of week |

Older values stay valid in v1 and mean: `roundup` and `aside` = `news`, `station_id` = `routine` with
`routine: station_id`. Readers must accept all seven values; writers should emit the four new ones
once the readers on master accept them.

## Settings (v1)

Every setting is changed from the station TUI. Each track prints a descriptor with
`<binary> settings --schema` (`settings.v1.schema.json`); the TUI draws a generic form from it and writes
`$RADIO_HOME/config/<track>.toml` (tmp + rename). Only the TUI writes `config/`; each track reads only its
own file and reloads it on change. Fixture: `fixtures/settings/voice.settings.json`.

Live radio effect: a segment may set `"effect": "am_1930s"`, meaning its audio is dry speech and the
player applies the 1930s radio chain live (mpv lavfi), using the "Radio sound" group of `config/player.toml`
(hiss, crackle, hum, band, saturation, echo, wow/flutter). Changes are heard immediately.

## Jingle library (on demand)

`segments/library/<id>.segment.json` (+ its audio beside it) are predefined jingles. They never air
automatically: the player lists them in its Jingles panel and airs one only when the user picks it.
Same segment v1 format; `expires_at` far in the future.

## Worker status (v1)

Each background worker (writer watch, voice watch) rewrites `$RADIO_HOME/status/<track>.status.json`
(`status.v1.schema.json`) at least every 30 s; the TUI's Station panel reads them. Older than 90 s = stale.
