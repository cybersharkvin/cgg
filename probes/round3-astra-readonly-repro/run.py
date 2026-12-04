#!/usr/bin/env python3
"""Usage: run.py BIN. Expected finding counts per repro (Python-checked)."""
import json
import subprocess
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
WANT = {
    "s01_deferred_join_pos": True,
    "s02_deferred_keyword_summary_pos": True,
    "s03_alias_survivors_pos": True,
    "s04_finally_active_reraise_pos": True,
    "s05_with_exit_break_pos": True,
    # `*{k: v}` unpacks keys: no flow (the program must not panic).
    "s06_huge_dict_splat_pos": False,
    # f: int key, no flow; g: tainted key flows.
    "s06b_dict_splat_keys": 1,
    "s07_deferred_splat_pos": True,
    "s08_deferred_mutation_pos": True,
    "s09_repeat_overflow_pos": True,
    "s10_conditional_attr_fallback_pos": True,
    # The cutoff stays, but must be counted.
    "s12_unknown_callback_depth_pos": "incomplete",
    "s12c_control_shallow_pos": True,
    "s13_finally_closure_cell_pos": True,
    "s14_create_task_callable_pos": True,
    "s15_binary_repeat_zero_neg": False,
    "s16_deferred_default_summary_pos": True,
}
binary = str(Path(sys.argv[1]).resolve())
ok = 0
for name, want in WANT.items():
    cmd = [binary, str(HERE / f"{name}.py"), "--lang", "python", "--jobs", "1",
           "--taint-source", r"(^|\.)source$@return", "--taint-sink", "sink$@#0",
           "--taint-format", "json", "--no-graph", "-q"]
    try:
        run = subprocess.run(cmd, capture_output=True, text=True, timeout=10)
        doc = json.loads(run.stdout)
        count, complete = len(doc["findings"]), doc["stats"]["complete"]
        if want == "incomplete":
            good = count > 0 or not complete
        elif isinstance(want, bool):
            good = (count > 0) == want
        else:
            good = count == want
        got = f"{count} complete={complete}"
    except subprocess.TimeoutExpired:
        good, got = False, "TIMEOUT"
    except ValueError:
        good, got = False, f"exit={run.returncode} {run.stderr.strip()[:120]}"
    ok += good
    if not good:
        print(f"FAIL {name}: want={want} got={got}")
print(f"{ok}/{len(WANT)} static repros as expected")
