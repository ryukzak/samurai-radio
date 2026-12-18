# How Samurai Radio was built

Samurai Radio Station started as a project for the **Health Samurai Hackathon 2026**, "a one-day AI
hackathon before Christmas" held on 18 December 2026. The rules were simple: start from nothing that
morning, use AI, and ship an MVP that keeps living after Christmas. Pitches were at 10:00 and demos at
17:00 CET.

The pitch, from the project card:

> Great tunes, fresh news, a little office gossip, and unexpected surprises.
> The soundtrack to life at Health Samurai. Turn it up. Stay tuned.

## The idea

A radio for the office that runs on your own Mac: mostly music, interrupted now and then by a vintage
announcer reading short news about what the team is doing. The music side was inspired by
[SuperGIT](https://github.com/Aitem/SuperGIT), which plays a radio stream through mpv; Samurai Radio
adapts its mpv-over-IPC pattern (MIT). The first music source is
[Music For Programming](https://musicforprogramming.net), streamed, never redistributed.

The announcer is in the style of a 1930s mid-Atlantic AM radio host. The voice is original: it was
designed from a description of traits (era, accent, showman energy), never cloned from a real person or
a character.

## How it was built: one person and a team of agents

The project was built by one developer directing [Claude Code](https://claude.com/claude-code) agents.
The developer made the decisions and approved each step; agents wrote the code, and a separate agent
checked each milestone before it was merged.

1. **Four approaches, one choice.** A first report compared four ways to build it. The choice: a Rust
   terminal app with mpv.
2. **Three tracks, joined only by files.** The work was split into three independent crates, each built
   by its own agent in its own git worktree:
   - **player** (`radio-player`): the TUI, music, and airing jingles;
   - **writer** (`radio-writer`): collects news and writes scripts with Claude;
   - **voice** (`radio-voice`): turns scripts into audio in the announcer's voice.

   They never import each other's code. They talk through a spool folder (`scripts/` → `segments/` →
   `aired/`) whose JSON formats are fixed in `contracts/`, so three agents could work in parallel
   without stepping on each other.
3. **All Rust, all local.** The voice track found that Qwen3-TTS runs on the Mac GPU from Rust (Candle
   and Metal), with no Python and no paid API. A 52-second script renders in about 92 seconds on an M2
   Pro. The writer uses the developer's own signed-in Claude Code CLI, so there is no API key.
4. **Blind voice casting.** Several candidate voices were designed and renamed A to G so nobody knew
   which description made which. The checking agent caught that clip lengths gave the mapping away, and
   the set was fixed before the vote. Takes B and D won; B became the station voice.
5. **Manual first.** Rather than an automatic station from day one, the TUI became a studio: write a
   jingle, voice it, tune the radio sound by ear, play it or schedule it. Automation comes once the
   manual flow sounds right.
6. **For the whole team.** The team includes Russian and Spanish speakers, so the announcer greets them
   in their languages too.

## Timeline of the hackathon day

All times CET, from the git history.

| Time | Milestone |
| --- | --- |
| 11:24 | Contracts v1: the JSON formats that join the three tracks |
| 11:31 | All-Rust skeleton: one crate per track |
| 11:39 | Voice: Qwen3-TTS running locally in Rust on Metal |
| 11:40 | Player P1: plays Music For Programming in a TUI |
| 11:49 | Writer T1: news collectors for GitHub and the blog |
| 12:03 | Player P2: seek ±30 s, playlist, resume |
| 12:11 | First merge into master (player P1 + P2) |
| 12:26 | Voice V1 merged; blind vote for the announcer |
| 12:31 | Writer: radio news from local git history, written by Claude |
| 12:35 | `make radio`: one entrance to the whole station |
| 12:38 | Writer merged; first full news bulletin end to end |
| 12:55 | Voice V2 and writer T2b built (render and news workers, settings), in review |
| 13:00 | Player P3 merged: settings screen, live radio sound, airing, fades |
| 13:10 | Writer T2b news worker and voice V2 render worker merged: the spool runs end to end |
| 13:24 | CI on GitHub Actions; the announcer speaks Russian and Spanish greetings |
| 13:54 | Release kit: `samurai-radio` command, `make install`, Homebrew formula |
| 14:11 | Player P3b merged: the 170 × 60 studio with a timeline, manual first |
| 14:43 | Jingle kinds: routine, news, breaking, retro (writer, voice and player) |
| 14:47 | Mouse support in the TUI; quieter radio noise |
| 15:06 | `make station`: a merge into master rebuilds the station and restarts it |
| 15:16 | One `config.toml` for all three programs, reloaded every second; weather now means repo and CI weather |
| 15:27 | The radio break-in: static rises under the music, the music dips, the announcer cuts in |
| 15:44 | Merge news since the last restart; Claude polishes hand-written drafts; jingles say *when* things happened |
| 15:52 | First step of the Writer desk: formats for drafts and the news inbox |
| 16:22 | The player takes the restart request (fade out, resume); merge news airs by itself 5 s after it is voiced; jingles 6 dB above the music |
| 16:26 | Names in the news: first names from commits, handles made speakable, bots skipped |
| 16:37 | End-to-end test: merge → rebuild → restart → news written → voiced → on air in about 35 s |
| 16:45 | Feature freeze: a stabilization pass over master (bug hunters, verify, fix, re-test) |

## Where it stands at the demo

- **A live station.** `make station` plays Music For Programming, and every merge into master
  rebuilds the station in the background, restarts it without losing the place, and airs a short
  bulletin about what was merged and who did it, in the announcer's voice, about a minute later.
- **A studio.** The TUI shows the timeline (what played, what is next), the jingle studio, the
  workers' state and a log. Jingles can be written by hand, polished by Claude, voiced, played now
  or scheduled.
- **An original voice.** Designed from a description, rendered locally on the Mac GPU, with a
  1930s AM sound baked in.
- **Built by agents, checked by agents.** Every milestone was built in its own worktree and verified
  by an independent agent before it was merged; about thirty verified merges in one day.

## Lessons from the day

- **Contracts first paid off.** Agreeing on the spool formats in the first hour let three tracks run in
  parallel all day with only additive changes.
- **An independent verifier finds real bugs.** Several milestones failed their first review (a
  timeline key acting on the wrong jingle, a lost calendar reminder, a test that only passed on macOS)
  and were fixed before they reached master.
- **Agents need a clear hand-off.** When the user sent new messages, agents sometimes took the newest
  message as their task and refused the assigned one; a delegation note in every task fixed it.
- **Hear it, don't just test it.** Loudness, the break-in and the voice were tuned by ear: the tests
  prove the order of events, the ear decides whether it sounds like radio.

See [ROADMAP.md](ROADMAP.md) for what is next.
