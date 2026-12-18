"""Validate spool files against the v1 contracts.

Usage: uv run --with jsonschema python contracts/validate.py [DIR ...]
With no DIR, validates contracts/fixtures. Exit code 1 on any error.
"""
import json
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


def validators():
    out = {}
    for suffix, name in SCHEMAS.items():
        schema = json.loads((ROOT / name).read_text())
        out[suffix] = Draft202012Validator(schema, format_checker=FormatChecker())
    return out


def main(dirs):
    vs = validators()
    errors = checked = 0
    for d in dirs or [ROOT / "fixtures"]:
        for path in sorted(pathlib.Path(d).rglob("*.json")):
            suffix = next((s for s in SCHEMAS if path.name.endswith(s)), None)
            if suffix is None:
                continue
            checked += 1
            doc = json.loads(path.read_text())
            problems = [e.message for e in vs[suffix].iter_errors(doc)]
            if suffix == ".segment.json" and not (path.parent / doc.get("audio", "")).is_file():
                problems.append(f"audio file missing: {doc.get('audio')}")
            for p in problems:
                errors += 1
                print(f"FAIL {path}: {p}")
    print(f"{checked} files checked, {errors} errors")
    return 1 if errors or not checked else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
