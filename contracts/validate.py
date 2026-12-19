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
    # Program clock (slots v1): the day files and the [schedule] table shown as JSON.
    ("state", re.compile(r"^slots-[0-9]{4}-[0-9]{2}-[0-9]{2}\.json$"), "slots.v1.schema.json", "day_file", None),
    ("config", re.compile(r"^schedule\.clock\.json$"), "slots.v1.schema.json", "clock_config", None),
]
# config/*.toml: the [schedule] table is checked against slots v1 when a TOML reader is available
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
    return out


def toml_schedule(path, vs):
    """Problems in the [schedule] table of a config/*.toml, or None when not checked."""
    if _toml is None:
        return None
    doc = _toml.loads(path.read_text())
    if "schedule" not in doc:
        return None
    return [e.message for e in vs[("slots.v1.schema.json", "clock_config")].iter_errors(doc["schedule"])]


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
                print(f"FAIL {path}: [schedule] {p}")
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
            if suffix == ".segment.json" and not (path.parent / doc.get("audio", "")).is_file():
                problems.append(f"audio file missing: {doc.get('audio')}")
            for p in problems:
                errors += 1
                print(f"FAIL {path}: {p}")
    print(f"{checked} files checked, {errors} errors")
    return 1 if errors or not checked else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
