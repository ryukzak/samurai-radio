# Contracts v1

- `script.v1.schema.json` — writer → voice, `scripts/<id>.script.json`
- `segment.v1.schema.json` — voice → player, `segments/<id>.segment.json` + `segments/<audio>`
- `aired.v1.schema.json` — player → writer, `aired/<id>.aired.json`

`fixtures/` holds samples for standalone tests. `fx-004-expired` has `expires_at` in the past and
must never air. Fixture audio is placeholder macOS `say` output, not the station voice.

Validate: `python3 contracts/validate.py [DIR ...]` (needs `jsonschema`).
A contract change needs the user's approval and bumps `v`.

Reserved, not contracts: `state/` belongs to the player (resume file) and `cache/` to whichever track writes it. Other tracks never write there.
