"""Self-test of validate.py for programs (rundown) and the cast: broken copies of the fixtures must fail.

Usage: python3 contracts/selftest.py   (a dev tool, like validate.py; needs jsonschema)
Writes the broken copies to a temporary folder and runs validate.py on each. Exit 1 if one is not caught.
"""
import json, sys, pathlib, subprocess, copy, tempfile, shutil
root = pathlib.Path(__file__).resolve().parent.parent
out = pathlib.Path(tempfile.mkdtemp(prefix="radio-selftest-"))
day = json.loads((root/"contracts/fixtures/state/slots-2027-01-08.json").read_text())
progs = json.loads((root/"contracts/fixtures/config/programs.json").read_text())
def sl(d, rid): return next(s for s in d["slots"] if s["id"].endswith(rid))
cases = {
 "routine meeting_after without block_id": lambda d: sl(d, "1445-reminder-5e1f0a2b-after").pop("block_id"),
 "meeting_before with origin clock": lambda d: sl(d, "1355-reminder-5e1f0a2b").__setitem__("origin", "clock"),
 "block_id to a missing block": lambda d: sl(d, "1430-news").__setitem__("block_id", "20270108-1430-meeting-deadbeef"),
 "unknown daypart": lambda d: sl(d, "1430-news").__setitem__("daypart", "Night"),
 "wrong program name": lambda d: sl(d, "1430-news").__setitem__("program", "6h"),
 "meeting block without event_uid": lambda d: d["blocks"][2].pop("event_uid"),
 "meeting block action music_only": lambda d: d["blocks"][2].__setitem__("action", "music_only"),
 "quiet block with a title": lambda d: d["blocks"][1].__setitem__("title", "Lunch"),
 "block ends before start": lambda d: d["blocks"][2].__setitem__("ends_at", d["blocks"][2]["starts_at"]),
 "blocks unsorted": lambda d: d["blocks"].reverse(),
 "duplicate block id": lambda d: d["blocks"].append(copy.deepcopy(d["blocks"][2])),
 "bad reason": lambda d: sl(d, "1430-news").__setitem__("reason", "lunch"),
 "program without hash": lambda d: d["program"].pop("hash"),
 "unknown program key": lambda d: d["program"].__setitem__("color", "red"),
 "dayparts overlap": lambda d: d["program"]["dayparts"][1].__setitem__("from", "2027-01-08T11:00:00Z"),
 "program news_every 20": lambda d: d["program"].__setitem__("news_every", 20),
 "program news_every as text": lambda d: d["program"].__setitem__("news_every", "15"),
 "program host_override not an id": lambda d: d["program"].__setitem__("host_override", "Gogo Yubari"),
}
pcases = {
 "length and end": lambda p: p["program"][3].__setitem__("length", "9h"),
 "news_every 20": lambda p: p["program"][0].__setitem__("news_every", 20),
 "talk cap 12": lambda p: p["program"][0].__setitem__("talk_cap_min_per_hour", 12),
 "bad time spec": lambda p: p["program"][1].__setitem__("weather_at", ["2h"]),
 "unknown preset": lambda p: p["program"][0].__setitem__("preset", "night"),
 "two auto": lambda p: [p["program"][i].__setitem__("auto", True) for i in (2, 3)],
 "auto with start now": lambda p: p["program"][0].__setitem__("auto", True),
 "duplicate name": lambda p: p["program"][1].__setitem__("name", "2h focus"),
 "daypart overlap": lambda p: p["program"][3]["daypart"][1].__setitem__("from", "12:00"),
 "no length nor end": lambda p: p["program"][0].pop("length"),
 "unknown key": lambda p: p["program"][0].__setitem__("volume", 3),
}
# Cast (v1 additive): (fixture path under contracts/fixtures, mutation).
def ln(d, i): return d["lines"][i]
ccases = {
 "cohost equals speaker": ("pending/state/slots-2027-01-11.json", lambda d: d["slots"][0].__setitem__("cohost", "kenta")),
 "cohost without speaker": ("pending/state/slots-2027-01-11.json", lambda d: d["slots"][0].pop("speaker")),
 "pinned without speaker": ("pending/state/slots-2027-01-11.json", lambda d: d["slots"][5].pop("speaker")),
 "handoff to a missing slot": ("pending/state/slots-2027-01-11.json", lambda d: d["slots"][2].__setitem__("handoff_to", "20270111-1001-news")),
 "handoff to an earlier slot": ("pending/state/slots-2027-01-11.json", lambda d: d["slots"][2].__setitem__("handoff_to", "20270111-0915-news")),
 "handoff to the same speaker": ("pending/state/slots-2027-01-11.json", lambda d: d["slots"][3].__setitem__("speaker", "kenta")),
 "bad speaker id": ("pending/state/slots-2027-01-11.json", lambda d: d["slots"][4].__setitem__("speaker", "Kenta Ikazuchi")),
 "duplicate speaker id": ("config/cast.json", lambda d: d["speakers"][1].__setitem__("id", "kenta")),
 "duplicate speaker name": ("config/cast.json", lambda d: d["speakers"][1].__setitem__("name", "Kenta Ikazuchi")),
 "speaker without gender": ("config/cast.json", lambda d: d["speakers"][0].pop("gender")),
 "gender other value": ("config/cast.json", lambda d: d["speakers"][0].__setitem__("gender", "robot")),
 "bad voice ref": ("config/cast.json", lambda d: d["speakers"][0].__setitem__("voice", "station-C.wav")),
 "host not a speaker": ("config/cast.json", lambda d: d.__setitem__("host", "arthur")),
 "duets with one speaker": ("config/cast.json", lambda d: d["speakers"].pop()),
 "unknown duet": ("config/cast.json", lambda d: d.__setitem__("duets", ["weather"])),
 "program host not a speaker": ("config/programs.json", lambda d: d["program"][0].__setitem__("host", "arthur")),
 "daypart hosts without by_daypart": ("config/programs.json", lambda d: d["program"][3]["daypart"][0].__setitem__("hosts", "alternate")),
 "one line": ("pending/scripts/fx-014-retro-duet.script.json", lambda d: d.__setitem__("lines", d["lines"][:1])),
 "five lines": ("pending/scripts/fx-014-retro-duet.script.json", lambda d: d["lines"].append(dict(ln(d, 0)))),
 "text not the joined lines": ("pending/scripts/fx-014-retro-duet.script.json", lambda d: d.__setitem__("text", d["text"] + " Extra.")),
 "one speaker in lines": ("pending/scripts/fx-014-retro-duet.script.json", lambda d: [l.__setitem__("speaker", "kenta") for l in d["lines"]]),
 "lead is not speaker": ("pending/scripts/fx-014-retro-duet.script.json", lambda d: d.__setitem__("speaker", "kaede")),
 "line times out of order": ("pending/segments/fx-014-retro-duet.segment.json", lambda d: ln(d, 2).__setitem__("start_seconds", 1.0)),
 "line after the audio": ("pending/segments/fx-014-retro-duet.segment.json", lambda d: ln(d, 3).__setitem__("end_seconds", 99.0)),
 "focus pin without repo": ("state/focus.json", lambda d: d.pop("repo")),
 "focus pin v2": ("state/focus.json", lambda d: d.__setitem__("v", 2)),
 "focus pin unknown key": ("state/focus.json", lambda d: d.__setitem__("until", "never")),
 "status breaking_focus bad how": ("status/writer.status.json", lambda d: d["breaking_focus"].__setitem__("how", "guess")),
 "status breaking_focus without line": ("status/writer.status.json", lambda d: d["breaking_focus"].pop("line")),
 "transcript not the joined lines": ("pending/segments/fx-014-retro-duet.segment.json", lambda d: d.__setitem__("transcript", "x")),
}
bad = 0
for name, (rel, f) in ccases.items():
    d = out/name.replace(" ", "_"); src = root/"contracts/fixtures"/rel
    dst = d/rel; dst.parent.mkdir(parents=True)
    x = json.loads(src.read_text()); f(x); dst.write_text(json.dumps(x, ensure_ascii=False))
    if src.name.endswith(".segment.json"):
        shutil.copy(src.parent/x["audio"], dst.parent/x["audio"])
    r = subprocess.run([sys.executable, str(root/"contracts/validate.py"), str(d)], capture_output=True, text=True)
    ok = r.returncode == 1
    bad += not ok
    print("fails as expected" if ok else "NOT CAUGHT     ", "|", name, "|", r.stdout.splitlines()[0][:150])
for name, f in list(cases.items()) + list(pcases.items()):
    d = out/name.replace(" ", "_")
    if name in cases:
        (d/"state").mkdir(parents=True); x = copy.deepcopy(day); f(x)
        (d/"state/slots-2027-01-08.json").write_text(json.dumps(x))
    else:
        (d/"config").mkdir(parents=True); x = copy.deepcopy(progs); f(x)
        (d/"config/programs.json").write_text(json.dumps(x))
    r = subprocess.run([sys.executable, str(root/"contracts/validate.py"), str(d)], capture_output=True, text=True)
    ok = r.returncode == 1
    bad += not ok
    print("fails as expected" if ok else "NOT CAUGHT     ", "|", name, "|", r.stdout.splitlines()[0][:150])
# The running program's overrides (v1 additive) must pass.
d = out/"program_overrides_valid"; (d/"state").mkdir(parents=True); x = copy.deepcopy(day)
x["program"].update(news_every=15, host_override="kaede")
(d/"state/slots-2027-01-08.json").write_text(json.dumps(x))
r = subprocess.run([sys.executable, str(root/"contracts/validate.py"), str(d)], capture_output=True, text=True)
bad += r.returncode != 0
print("passes as expected" if r.returncode == 0 else "REJECTED       ", "|", "program overrides valid", "|", r.stdout.splitlines()[0][:150] if r.stdout else "")
shutil.rmtree(out)
print("uncaught:", bad)
sys.exit(1 if bad else 0)
