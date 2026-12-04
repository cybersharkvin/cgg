#!/usr/bin/env python3
"""Re-run Kimi's round-2 probes against a cgg binary; print mismatches.

usage: probe2.py BIN [NAME_SUBSTRING]
"""
import json
import subprocess
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
BIN = sys.argv[1]
ONLY = sys.argv[2] if len(sys.argv) > 2 else ""

bad = 0
total = 0
for row in json.loads((HERE / "probe2-results.json").read_text()):
    name = f"{row['group']}_{row['name']}"
    if ONLY and ONLY not in name:
        continue
    path = HERE / "probes" / f"{name}.py"
    cmd = [BIN, str(path), "--lang", "python", "--jobs", "1",
           "--taint-source", "(^|\\.)source$@return", "--taint-sink", "sink$@#0",
           "--taint-format", "json", "--no-graph", "-q"]
    p = subprocess.run(cmd, capture_output=True, text=True, timeout=60)
    total += 1
    try:
        doc = json.loads(p.stdout)
    except json.JSONDecodeError:
        bad += 1
        print(f"ERROR {name}: exit {p.returncode} {p.stderr.strip()[:200]}")
        continue
    got = len(doc["findings"])
    if (got > 0) != (row["want"] > 0):
        bad += 1
        print(f"FAIL {name}: want {'finding' if row['want'] else 'none'}, got {got}, complete={doc['stats']['complete']}")
print(f"{total - bad}/{total} probes as expected")
