"""Self-test of validate.py for programs (rundown): broken copies of the fixtures must fail.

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
bad = 0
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
shutil.rmtree(out)
print("uncaught:", bad)
sys.exit(1 if bad else 0)
