"""Validate spool files against the v1 contracts.

Usage: uv run --with jsonschema python contracts/validate.py [DIR ...]
With no DIR, validates contracts/fixtures. Exit code 1 on any error.
"""
import json
import re
import pathlib
import sys

from jsonschema import Draft202012Validator, FormatChecker

ROOT = pathlib.Path(__file__).resolve().parent
SCHEMAS = {
    ".script.json": "script.v1.schema.json",
    ".segment.json": "segment.v1.schema.json",
    ".aired.json": "aired.v1.schema.json",
    ".settings.json": "settings.v1.schema.json",
    ".status.json": "status.v1.schema.json",
}
# Files picked by path (writer desk, station supervisor): (parent dir, file-name regex, schema, $defs entry, grandparent dir).
BY_PATH = [
    (None, re.compile(r"^draft\.json$"), "draft.v1.schema.json", "draft", "drafts"),
    (None, re.compile(r"^v[1-9][0-9]*\.json$"), "draft.v1.schema.json", "version", "drafts"),
    ("inbox", re.compile(r"^items\.json$"), "inbox.v1.schema.json", "items_file", None),
    ("inbox", re.compile(r"^state\.json$"), "inbox.v1.schema.json", "state_file", None),
    # Station supervisor files (whole schema, no $defs entry).
    ("control", re.compile(r"^restart\.json$"), "restart.v1.schema.json", None, None),
    ("state", re.compile(r"^station\.json$"), "station.v1.schema.json", None, None),
    # Writer: the pinned breaking-news repo.
    ("state", re.compile(r"^focus\.json$"), "focus.v1.schema.json", None, None),
    # Program clock (slots v1): the day files and the [schedule] table shown as JSON.
    ("state", re.compile(r"^slots-[0-9]{4}-[0-9]{2}-[0-9]{2}\.json$"), "slots.v1.schema.json", "day_file", None),
    ("config", re.compile(r"^schedule\.clock\.json$"), "slots.v1.schema.json", "clock_config", None),
    # Programs (rundown): [[program]] tables shown as JSON (config/programs*.json).
    ("config", re.compile(r"^programs(\.[a-z0-9_-]+)?\.json$"), "slots.v1.schema.json", "programs_config", None),
    # Cast: the [station] table (speakers) shown as JSON (config/cast*.json).
    ("config", re.compile(r"^cast(\.[a-z0-9_-]+)?\.json$"), "cast.v1.schema.json", "station_config", None),
]
# The default cast when config.toml has no [[station.speakers]]: kenta, kaede; the first default
# cast's ids (buster, viola; renamed 2026-12-21) are still read as aliases of them.
LEGACY_IDS = {"buster": "kenta", "viola": "kaede"}
DEFAULT_SPEAKERS = {"kenta", "kaede", *LEGACY_IDS}
PRESETS = {"focus-2h", "half-day-4h", "long-6h", "workday"}
# config/*.toml: the [schedule] table and the [[program]] tables are checked against slots v1 when a TOML reader is available
# (Python 3.11 tomllib, or the tomli package); otherwise the TOML files are skipped with a note.
try:
    import tomllib as _toml
except ImportError:
    try:
        import tomli as _toml
    except ImportError:
        _toml = None


def validators():
    out = {}
    for suffix, name in SCHEMAS.items():
        schema = json.loads((ROOT / name).read_text())
        out[suffix] = Draft202012Validator(schema, format_checker=FormatChecker())
    for _, _, name, ref, _ in BY_PATH:
        schema = json.loads((ROOT / name).read_text())
        if ref is None:
            out[(name, ref)] = Draft202012Validator(schema, format_checker=FormatChecker())
            continue
        sub = {**schema, "$ref": f"#/$defs/{ref}"}
        for k in ("if", "then", "else"):
            sub.pop(k, None)
        out[(name, ref)] = Draft202012Validator(sub, format_checker=FormatChecker())
    return out


def pick(path):
    """Return the validator key for PATH, or None if it is not a contract file."""
    suffix = next((s for s in SCHEMAS if path.name.endswith(s)), None)
    if suffix:
        return suffix
    for parent, rx, name, ref, grand in BY_PATH:
        if not rx.match(path.name):
            continue
        if parent and path.parent.name != parent:
            continue
        # drafts/<id>/draft.json and drafts/<id>/v<N>.json (not drafts/.trash/...)
        if grand and (path.parent.parent.name != grand or path.parent.name.startswith(".")):
            continue
        return (name, ref)
    return None


def day_file_problems(path, doc):
    """Checks the schema cannot express: file name, unique ids, id date, order."""
    out = []
    if not isinstance(doc, dict) or not isinstance(doc.get("slots"), list):
        return out
    date = path.name[len("slots-"):-len(".json")]
    if doc.get("date") != date:
        out.append(f"date {doc.get('date')} does not match the file name")
    ids = [s.get("id") for s in doc["slots"] if isinstance(s, dict)]
    dup = sorted({i for i in ids if ids.count(i) > 1})
    if dup:
        out.append(f"duplicate slot ids: {dup}")
    stamp = date.replace("-", "")
    out += [f"slot {i} is not dated {stamp}" for i in ids if isinstance(i, str) and not i.startswith(stamp)]
    keys = [(s.get("at", ""), s.get("id", "")) for s in doc["slots"] if isinstance(s, dict)]
    if keys != sorted(keys):
        out.append("slots are not sorted by at, then id")
    out += rundown_problems(doc, stamp)
    out += cast_slot_problems(doc)
    return out


def cast_slot_problems(doc):
    """Cast: cohost differs from speaker; handoff_to names a later slot of the file read by the other host."""
    out = []
    by_id = {s.get("id"): s for s in doc["slots"] if isinstance(s, dict)}
    for s in by_id.values():
        sid = s.get("id")
        if s.get("cohost") and s.get("cohost") == s.get("speaker"):
            out.append(f"slot {sid}: cohost equals speaker")
        h = s.get("handoff_to")
        if not h:
            continue
        t = by_id.get(h)
        if t is None:
            out.append(f"slot {sid}: handoff_to {h} is not in the file")
        elif t.get("at", "") <= s.get("at", ""):
            out.append(f"slot {sid}: handoff_to {h} is not later")
        elif t.get("speaker") == s.get("speaker"):
            out.append(f"slot {sid}: handoff_to {h} has the same speaker")
    prog = doc.get("program")
    if isinstance(prog, dict):
        for d in prog.get("dayparts", []):
            if isinstance(d, dict) and d.get("hosts") == "alternate" and prog.get("hosts") != "by_daypart":
                out.append(f"daypart {d.get('name')}: hosts only with program hosts = by_daypart")
    return out


def cast_problems(station, programs=None):
    """Cast: unique ids and names, host refs exist, duets need two speakers (station = [station] table or None)."""
    out = []
    station = station if isinstance(station, dict) else {}
    sp = [s for s in station.get("speakers", []) if isinstance(s, dict)]
    ids = [s.get("id") for s in sp]
    names = [s.get("name") for s in sp]
    for what, xs in (("speaker ids", ids), ("speaker names", names)):
        dup = sorted({x for x in xs if xs.count(x) > 1})
        if dup:
            out.append(f"duplicate {what}: {dup}")
    known = set(ids) | {o for o, n in LEGACY_IDS.items() if n in ids} if sp else DEFAULT_SPEAKERS
    if station.get("host") and station["host"] not in known:
        out.append(f"[station] host {station['host']} is not a speaker")
    if sp and len(sp) < 2 and station.get("duets"):
        out.append("[station] duets need two or more speakers (set duets = [])")
    for p in programs or []:
        if not isinstance(p, dict):
            continue
        refs = [("", p.get("host"))] + [(f" daypart {d.get('name')}", d.get("host"))
                                        for d in p.get("daypart", []) if isinstance(d, dict)]
        out += [f"program {p.get('name')}{w}: host {h} is not a speaker" for w, h in refs if h and h not in known]
        for d in p.get("daypart", []):
            if isinstance(d, dict) and "hosts" in d and p.get("hosts") != "by_daypart":
                out.append(f"program {p.get('name')} daypart {d.get('name')}: hosts only with hosts = by_daypart")
    return out


def lines_problems(doc, text_key):
    """Cast: a two-voice jingle's text is its lines joined by a blank line, two speakers, lead = speaker."""
    out = []
    lines = doc.get("lines") if isinstance(doc, dict) else None
    if not isinstance(lines, list) or not lines:
        return out
    lines = [l for l in lines if isinstance(l, dict)]
    if doc.get(text_key) != "\n\n".join(l.get("text", "") for l in lines):
        out.append(f"{text_key} is not the lines joined with a blank line")
    if len({l.get("speaker") for l in lines}) < 2:
        out.append("lines need at least two speakers")
    if "speaker" in doc and doc["speaker"] != lines[0].get("speaker"):
        out.append("speaker is not the first line's speaker")
    prev = 0.0
    for i, l in enumerate(lines):
        a, b = l.get("start_seconds"), l.get("end_seconds")
        if a is None and b is None:
            continue
        if a is None or b is None or not (prev <= a < b):
            out.append(f"line {i}: start/end seconds missing or out of order")
        elif b > doc.get("duration_seconds", b):
            out.append(f"line {i}: ends after the audio")
        else:
            prev = b
    return out


def rundown_problems(doc, stamp):
    """Programs (rundown): blocks, block links, dayparts."""
    out = []
    blocks = [b for b in doc.get("blocks", []) if isinstance(b, dict)]
    bids = [b.get("id") for b in blocks]
    dup = sorted({i for i in bids if bids.count(i) > 1})
    if dup:
        out.append(f"duplicate block ids: {dup}")
    out += [f"block {i} is not dated {stamp}" for i in bids if isinstance(i, str) and not i.startswith(stamp)]
    keys = [(b.get("starts_at", ""), b.get("id", "")) for b in blocks]
    if keys != sorted(keys):
        out.append("blocks are not sorted by starts_at, then id")
    out += [f"block {b.get('id')} ends before it starts" for b in blocks
            if b.get("ends_at", "") <= b.get("starts_at", "")]
    prog = doc.get("program")
    parts = set()
    if isinstance(prog, dict):
        if prog.get("ends_at", "") <= prog.get("started_at", ""):
            out.append("program ends before it starts")
        dps = [d for d in prog.get("dayparts", []) if isinstance(d, dict)]
        parts = {d.get("name") for d in dps}
        for a, b in zip(dps, dps[1:]):
            if b.get("from", "") < a.get("to", ""):
                out.append(f"dayparts {a.get('name')} and {b.get('name')} overlap or are not in order")
    for s in doc["slots"]:
        if not isinstance(s, dict):
            continue
        if s.get("block_id") and s["block_id"] not in bids:
            out.append(f"slot {s.get('id')}: block_id {s['block_id']} is not in blocks")
        if s.get("daypart") and s["daypart"] not in parts:
            out.append(f"slot {s.get('id')}: daypart {s['daypart']} is not in program.dayparts")
        if s.get("program") and (not isinstance(prog, dict) or s["program"] != prog.get("name")):
            out.append(f"slot {s.get('id')}: program {s['program']} is not the day's program")
    for b in blocks:
        if b.get("daypart") and b["daypart"] not in parts:
            out.append(f"block {b.get('id')}: daypart {b['daypart']} is not in program.dayparts")
    return out


def programs_problems(doc):
    """Checks the schema cannot express across [[program]] tables."""
    out = []
    progs = [p for p in doc.get("program", []) if isinstance(p, dict)] if isinstance(doc, dict) else []
    names = [p.get("name") for p in progs]
    dup = sorted({n for n in names if names.count(n) > 1})
    if dup:
        out.append(f"duplicate program names: {dup}")
    auto = [p.get("name") for p in progs if p.get("auto")]
    if len(auto) > 1:
        out.append(f"more than one program has auto = true: {auto}")
    for p in progs:
        n = p.get("name")
        if p.get("auto") and p.get("start", "now" if "preset" not in p else "") == "now":
            out.append(f"program {n}: auto = true needs start = \"HH:MM\" (or a preset with one)")
        if "preset" not in p and "length" not in p and "end" not in p:
            out.append(f"program {n}: needs length or end (or a preset)")
        dps = [d for d in p.get("daypart", []) if isinstance(d, dict)]
        dn = [d.get("name") for d in dps]
        if len(set(dn)) != len(dn):
            out.append(f"program {n}: duplicate daypart names")
        absolute = [d for d in dps if not str(d.get("from", "+")).startswith(("+", "-"))
                    and not str(d.get("to", "+")).startswith(("+", "-"))]
        for d in absolute:
            if d["to"] <= d["from"]:
                out.append(f"program {n}: daypart {d.get('name')} ends before it starts")
        for a, b in zip(absolute, absolute[1:]):
            if b["from"] < a["to"]:
                out.append(f"program {n}: dayparts {a.get('name')} and {b.get('name')} overlap or are not in order")
    return out


def toml_schedule(path, vs):
    """Problems in the [schedule] table of a config/*.toml, or None when not checked."""
    if _toml is None:
        return None
    doc = _toml.loads(path.read_text())
    if "schedule" not in doc and "program" not in doc and "station" not in doc:
        return None
    out = []
    if "schedule" in doc:
        out += [f"[schedule] {e.message}" for e in vs[("slots.v1.schema.json", "clock_config")].iter_errors(doc["schedule"])]
    if "program" in doc:
        sub = {"program": doc["program"]}
        out += [f"[[program]] {e.message}" for e in vs[("slots.v1.schema.json", "programs_config")].iter_errors(sub)]
        out += [f"[[program]] {p}" for p in programs_problems(sub)]
    if "station" in doc:
        out += [f"[station] {e.message}" for e in vs[("cast.v1.schema.json", "station_config")].iter_errors(doc["station"])]
    out += cast_problems(doc.get("station"), doc.get("program"))
    return out


def main(dirs):
    vs = validators()
    errors = checked = 0
    for d in dirs or [ROOT / "fixtures"]:
        for path in sorted(pathlib.Path(d).rglob("*.toml")):
            if path.parent.name != "config":
                continue
            problems = toml_schedule(path, vs)
            if problems is None:
                if _toml is None:
                    print(f"skip {path}: no TOML reader (Python < 3.11 without tomli)")
                continue
            checked += 1
            for p in problems:
                errors += 1
                print(f"FAIL {path}: {p}")
        for path in sorted(pathlib.Path(d).rglob("*.json")):
            suffix = pick(path)
            if suffix is None:
                continue
            checked += 1
            doc = json.loads(path.read_text())
            if isinstance(suffix, tuple) and suffix[1] == "version":
                m = re.match(r"^v([0-9]+)\.json$", path.name)
                if isinstance(doc, dict) and doc.get("n") != int(m.group(1)):
                    errors += 1
                    print(f"FAIL {path}: n={doc.get('n')} does not match the file name")
            problems = [e.message for e in vs[suffix].iter_errors(doc)]
            if suffix == ("slots.v1.schema.json", "day_file"):
                problems += day_file_problems(path, doc)
            if suffix == ("slots.v1.schema.json", "programs_config"):
                problems += programs_problems(doc)
                problems += cast_problems(None, doc.get("program") if isinstance(doc, dict) else None)
            if suffix == ("cast.v1.schema.json", "station_config"):
                problems += cast_problems(doc)
            if suffix == ".script.json":
                problems += lines_problems(doc, "text")
            if suffix == ".segment.json":
                problems += lines_problems(doc, "transcript")
            if suffix == ".segment.json" and not (path.parent / doc.get("audio", "")).is_file():
                problems.append(f"audio file missing: {doc.get('audio')}")
            for p in problems:
                errors += 1
                print(f"FAIL {path}: {p}")
    print(f"{checked} files checked, {errors} errors")
    return 1 if errors or not checked else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
