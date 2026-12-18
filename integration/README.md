# Integration glue (orchestrator-owned)

Shell glue that joins the tracks through their CLIs and spool files. Not part of any track.

- `make jingle`: list predefined jingles (`jingles/*.txt`, first line `# sting: chime|flash|none`).
- `make jingle NAME=intro` / `NAME=all` / `TEXT="..." [STING=flash]`: render with the station voice
  (VOICE=B|D), add the original stings and the 1930s AM sound, and play (SILENT=1 for no sound).
  Renders are cached in `out/jingles/`; FRESH=1 re-renders.
- `make demo-news` (after the writer merge): local git history -> writer scripts -> voice -> radio news.

Voice models and the blind takes come from the voice worktree's gitignored `spike/` until V2 fixes the voice.
