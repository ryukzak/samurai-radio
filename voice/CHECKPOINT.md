# Voice track: checkpoint V2e "The voice part of CFG: one config.toml, live"

Branch `track/voice` on top of master `6f3df9b`: `2c13d34` (code + tests), `1b78cdc`
(`make demo-v2e`), plus this report. The V2d report (jingle kinds) is in git history at `9227bca`.

**Result:** the voice reads its settings from the `[voice]` table of `$RADIO_HOME/config.toml`
(contracts/README.md "Settings (v1)"). `radio-voice watch` checks the file every second and
uses changes from the next jingle on. A broken edit is reported in the log and in the worker
status, and the last good values stay. `render`, `preview` and `settings` read the file once.
When `config.toml` is missing and old files exist, the voice builds the file from them. This is
safe when the player and the writer migrate at the same moment. No test or demo wrote your real
`~/.samurai-radio/config.toml`. Tests use temporary homes; I only checked, read-only, that your
file already has a `[voice]` table.

## 1. What was built

- **`src/cfgfile.rs`** (new): the file, migration and live reload. `src/config.rs` keeps the
  values and the descriptor.
- **Reading** (`Config::from_table`, `from_config_toml`):
  - A key that is absent takes its default. A missing `[voice]` table or missing file means all
    defaults.
  - An unknown key gives a warning (`[voice] mystery: unknown key, ignored`).
  - A wrong type, an out-of-range number or an unknown choice is an error. That key keeps its
    **last good** value, and the other keys still apply.
  - **Change from V2d:** an out-of-range number used to be clamped. Now it keeps the last good
    value, as the contract says.
  - A file that does not parse changes nothing and is reported with its line number.
- **Live reload** (`Watched`, `spawn_refresher`):
  - A background thread in `watch` compares mtime and size every 1 s. The render loop takes a
    copy of the settings when each jingle starts.
  - A file that changes while it is being read is read again on the next tick, so a half-written
    in-place save is never applied.
  - If the file disappears, the last values stay.
  - Each reload logs only what changed (`config reloaded: speed 1.2 -> 0.9`).
  - The worker status message ends with `config.toml: reloaded 14:53:02` or with the error,
    e.g. `config.toml: line 39: extra '=' ...; keeping the last good values`. It is still the
    same status v1 `message` field.
- **Migration** (`ensure`, run by `watch`, `render`, `preview` and `settings`):
  - It only runs when `config.toml` is missing and at least one old file exists:
    `config/player.toml`, `config/writer.toml`, `writer.toml`, `config/voice.toml`.
  - Each table is built in place:
    - `[player]`: the old player keys as they were.
    - `[writer]`: the old keys minus `repos`.
    - `[[writer.repos]]`: the `writer.toml` `[github] repos`, then each old `[writer] repos`
      folder. A folder whose `origin` (`git config remote.origin.url`; https, ssh and scp
      forms) points at one of those GitHub repos joins that entry's `paths`. Other folders get
      a paths-only entry.
    - `[writer.sources.*]`: the other `writer.toml` tables, without `version` and
      `github.repos`.
    - `[voice]`: self-documenting (see the next item).
  - The file starts with the contract header and gets explanation comments above the repos and
    sources. The old files are renamed to `*.migrated`.
  - **Race-safe:** the text goes to a private tmp file (`O_EXCL`), which is then hard-linked to
    `config.toml`. The link fails if the file already exists, so it never overwrites, and only
    the one program that wins renames the old files. A program that loses logs "created by
    another program meanwhile; reading it" and reads the winner's file. An existing
    `config.toml` is never touched.
- **Self-documenting `[voice]`:**
  - Every setting from the descriptor (`settings --schema`, still the single source) gets the
    comment `# <label>: <help> (<range/choices>, default <d>).`
  - Old values are written as live lines. Every other setting is a commented-out default
    (`# stings = true`).
  - Old keys that are not voice settings are kept, with a note.
- **`radio-voice settings`** prints the file path, its state (reloaded at / error) and the
  effective values.
- **Dependency:** `toml_edit 0.25` (it was already in the local cargo cache), used to rebuild the
  other tracks' old files with their comments and order kept.

## 2. How it was tested (real output)

`make test`: 70 unit tests plus 2 real-model renders, all pass. The new tests in
`cfgfile::tests` / `config::tests`:

- `live_reload_within_a_second`: uses the real 1 s refresher.
  - An in-place edit (truncate + write, same inode) was applied after **1.02 s**.
  - A write-new-file-then-rename edit was applied after **0.995 s**.
  - A broken file left speed and stings unchanged and gave the note `config.toml: line 2: ...`.
  - `speed = 7` with `voice = "D"`: the voice changed and the speed stayed at 0.95.
  - After a fix, the note reads `config.toml: reloaded HH:MM:SS`.
- `migration_from_old_files`:
  - Input: old files in `tests/data/migrate/`, plus three temporary git repos (two clones of
    `HealthSamurai/sansara` with ssh and https origins in different letter case, and one
    non-GitHub repo).
  - The result has the same tables as `contracts/fixtures/config/config.toml`. Both sansara
    clones joined the GitHub entry, and the non-GitHub repo got a paths-only entry.
  - `[writer.sources]` equals the fixture's orgs and blog.
  - The old files are now `*.migrated`. A second start returns `Present` and changes nothing.
- `migration_is_race_safe`: 5 rounds × 8 threads migrated one home at the same moment. Exactly 1
  thread won each round, all 8 read speed 1.1, and no `.tmp` file was left behind.
- `existing_config_toml_is_never_touched`, `nothing_to_migrate_creates_nothing`,
  `reads_the_contract_fixture`.
- `voice_table_lists_every_setting_with_a_comment`: every descriptor key has its comment line
  right above it. Uncommenting every default line gives back exactly the default config.
- `comment_format`, `github_urls`, and the status message carrying the config note.

`SILENT=1 make demo-v2e` (real output, paths shortened):

```
== 2. race: four programs migrate the same home at once
   14:52:56 voice: created .../config.toml from .../config/voice.toml
   14:52:56 voice: config.toml was created by another program meanwhile; reading it   (x3)
   speed seen by each: speed:1.1 speed:1.1 speed:1.1 speed:1.1
== 3. live reload in radio-voice watch
-- edit in place (like vim/nano): speed = 1.2 -> 0.9
   [+0.80 s] 14:52:58 voice: config reloaded: speed 1.2 -> 0.9
-- write a new file and rename it over (like VS Code / the TUI): # stings = true -> stings = false
   [+1.00 s] 14:52:59 voice: config reloaded: stings true -> false
   status: watching scripts/, 0 rendered today; config.toml: reloaded 14:52:59
-- a broken edit: 'speed = = 1.1'
   [+0.63 s] voice: config: config.toml: line 39: extra `=`, expected nothing; keeping the last good values
   status: watching scripts/, 0 rendered today; config.toml: line 39: extra `=`, expected nothing; keeping the last good values
-- a value out of range: speed = 7 (the other keys still apply)
   [+0.59 s] voice: config: config.toml: [voice] speed = 7 is out of range 0.8..1.3; keeping 0.9
   [+0.04 s] voice: config reloaded: voice "D" -> "B"
-- fixed: speed = 1.15
   [+0.57 s] voice: config reloaded: speed 0.9 -> 1.15
-- a script arrives: rendered with voice B, speed 1.15, stings off
   14:53:03 voice: render fx-006-routine-intro (kind routine, sting off, priority 20, voice B, 0 queued after it)
   14:53:26 voice: wrote .../segments/fx-006-routine-intro.segment.json (9.6 s audio, -16 LUFS, effect none (baked)) in 23.2 s
== contracts/validate.py (dev tool):
2 files checked, 0 errors
```

The migrated `[voice]` table from the demo (first lines; every key has a comment):

```
[voice]
# Station voice: Which station reference to clone: B (station voice) or D (alternative) (B / D, default "B").
voice = "D"
# Language: auto: each sentence in its own language (...). Same station voice in all three (auto / en / ru / es, default "auto").
# language = "auto"
# Talking speed: Tempo change with pitch kept, applied to the whole jingle (0.8 to 1.3 x, default 1.05).
speed = 1.2
# Silence before intro: Gap after the music ducks, before the sting (0 to 3 s, default 0.2).
# intro_silence = 0.2
...
```

Try it: `cd /Users/samurai/src/samurai-radio-wt/voice/voice && make demo-v2e` (add `SILENT=1`
for no sound).

## 3. Decisions needed / contract notes

1. **Who creates a fresh file.** The voice creates `config.toml` only when there is an old file
   to migrate. On a fresh install with no old files it creates nothing and uses the defaults.
   I assumed the TUI makes the first file. If you want the voice to write its self-documenting
   `[voice]` table on a fresh install too, say so.
2. **Migration only covers what the voice knows about the other tracks.** If the voice wins the
   race, `[player]` and `[writer]` are copied as they were, with their old comments. They do not
   get descriptor comments for every key, because the voice cannot read another track's
   descriptor. Contract proposal: when a track's own table has no comment for a key, the TUI (or
   that track) adds the missing comments later. The contract already says "when the TUI sets a
   key that has no comment yet, it adds one".
3. **Old folders whose origin is a GitHub repo not in `writer.toml`** become paths-only entries.
   I did not add `github = ...` to them, because that would turn on GitHub collectors nobody asked
   for. The writer's wizard can offer to add it.
4. **A missing table is not filled in later.** If `config.toml` exists but has no `[voice]`
   table while `config/voice.toml` is still there, nothing is merged in, so an existing
   `config.toml` is never rewritten. Your real file already has `[voice]`. Your real
   `config/voice.toml` is still there and no longer read; you can rename it to
   `voice.toml.migrated` yourself.
5. The descriptor keeps `"live": false` for every voice key. A change applies from the next
   jingle, not to audio already playing.
