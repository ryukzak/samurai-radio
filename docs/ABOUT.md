# Samurai Radio Station

> Great tunes, fresh news, a little office gossip, and unexpected surprises.
> The soundtrack to life at Health Samurai.
> Turn it up. Stay tuned.

Samurai Radio is a local radio station for your Mac. It plays music most of the time, and now and then a
1930s AM-radio announcer cuts in with short news jingles about what the team is building: merges, new
branches, releases, and whatever you type in yourself. Everything runs on your machine. The announcer's
voice is generated locally, and so is the crackle.

## What it does

- **Music:** streams [Music For Programming](https://musicforprogramming.net) through mpv, with seek,
  playlist and resume.
- **News:** reads local git history (later GitHub, the blog, the calendar) and has a local model
  (Qwen3-4B, on the Mac) write it up as a 1930s radio bulletin; the signed-in Claude Code CLI is an
  optional backend and the templates an offline one.
- **Voice:** an original announcer voice, designed from a text description and rendered locally with
  Qwen3-TTS on the Mac GPU (Rust, Candle, Metal). It greets the team in English, Russian and Spanish.
- **Radio sound:** band-limited AM tone, hiss, crackle, hum, tube saturation and wow, applied live, so
  you can tune it by ear while a jingle plays.
- **One terminal UI** (170 × 60): the day's rundown, a detail pane for every jingle, a program
  editor, a music picker and one log. The station runs by itself: it plans the day from a program,
  writes and voices each jingle before its time, and goes quiet during your meetings.

## GitHub "About" box

Short description (paste into the repo's About field):

> A local AI radio station for your Mac: music, fresh team news and office gossip read by a 1930s AM
> announcer. Rust TUI, local Qwen3-TTS voice, news written by a local LLM (Claude optional).
> Built at the Health Samurai Hackathon 2026.

Topics: `rust`, `tui`, `ratatui`, `radio`, `text-to-speech`, `qwen3-tts`, `candle`, `metal`, `mpv`,
`claude`, `ai-agents`, `hackathon`
