"""Check that every contracts/*.schema.json is itself a valid Draft 2020-12 JSON Schema.

Dev tool for CI (like contracts/validate.py), not part of the product.
Usage: python3 ci/check_schemas.py   (needs: pip install jsonschema)
"""
import json
import pathlib
import sys

from jsonschema import Draft202012Validator
from jsonschema.exceptions import SchemaError

ROOT = pathlib.Path(__file__).resolve().parent.parent / "contracts"


def main():
    errors = 0
    paths = sorted(ROOT.glob("*.schema.json"))
    for path in paths:
        try:
            schema = json.loads(path.read_text())
            declared = schema.get("$schema", "")
            if "2020-12" not in declared:
                raise SchemaError(f"$schema is {declared!r}, expected draft 2020-12")
            Draft202012Validator.check_schema(schema)
            print(f"ok   {path.name}")
        except (json.JSONDecodeError, SchemaError) as e:
            errors += 1
            print(f"FAIL {path.name}: {getattr(e, 'message', e)}")
    print(f"{len(paths)} schemas checked, {errors} errors")
    return 1 if errors or not paths else 0


if __name__ == "__main__":
    sys.exit(main())
