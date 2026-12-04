#!/usr/bin/env python3
"""Re-run Kimi's probe suite against a cgg binary; print mismatches.

usage: probe.py BIN [NAME_SUBSTRING]
"""
import json
import subprocess
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
SUITE = HERE / "suite"
BIN = sys.argv[1]
ONLY = sys.argv[2] if len(sys.argv) > 2 else ""

expected = {}
for name in ("probe-results.json", "probe-results2.json"):
    for row in json.loads((HERE / name).read_text()):
        expected[row["name"]] = row["expected"]
# Mislabeled in the first suite: the lambda reads `x` after `x = ""`, so
# Python passes "" to the sink. The second suite's closure_late_clean_neg is
# the same program, expected clean.
expected["closure_late_binding_pos"] = False

# Anchored: `source$` alone also matches `asource()`, which made
# async_unawaited_source_neg test the selector instead of coroutines.
SOURCE = "(^|\\.)source$@return"

bad = 0
total = 0
for path in sorted(SUITE.glob("*.py")):
    name = path.stem
    if ONLY and ONLY not in name:
        continue
    want = expected.get(name, name.endswith("_pos") or name.endswith("_one"))
    cmd = [BIN, str(path), "--lang", "python", "--jobs", "1",
           "--taint-source", SOURCE, "--taint-sink", "sink$@#0",
           "--taint-format", "json", "--no-graph", "-q"]
    if name.startswith(("fstring_format_spec_sanitized", "sanitizer_")):
        cmd += ["--taint-sanitizer", "clean$@return"]
    p = subprocess.run(cmd, capture_output=True, text=True, timeout=30)
    total += 1
    try:
        doc = json.loads(p.stdout)
    except json.JSONDecodeError:
        print(f"ERROR {name}: exit {p.returncode} {p.stderr.strip()[:200]}")
        bad += 1
        continue
    n = len(doc["findings"])
    ok = (n == 1) if name == "call_site_context_sink_one" else ((n > 0) == want)
    if not ok:
        bad += 1
        print(f"FAIL {name}: want {'finding' if want else 'none'}, got {n}")
print(f"{total - bad}/{total} probes as expected")
