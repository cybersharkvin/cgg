#!/usr/bin/env python3
"""Sequential taint timing over the Pysa corpus fixtures, alternating builds.

Usage: fixture_timing.py FIXTURES_DIR CORPUS_RUN_DIR NAME=BIN [NAME=BIN ...] [--runs N]

CORPUS_RUN_DIR is an output directory of corpus/run-pysa-corpus.py; its
reports/<fixture>/rules.json files are the per-fixture rules. Each run
analyzes every fixture once per build, one process at a time (--jobs 1).
"""
import argparse
import pathlib
import statistics
import subprocess
import time

parser = argparse.ArgumentParser()
parser.add_argument("fixtures", type=pathlib.Path)
parser.add_argument("corpus_run", type=pathlib.Path)
parser.add_argument("builds", nargs="+")
parser.add_argument("--runs", type=int, default=5)
args = parser.parse_args()

builds = dict(build.split("=", 1) for build in args.builds)
rules = sorted((args.corpus_run / "reports").glob("*/rules.json"))
totals = {name: [] for name in builds}
for _ in range(args.runs):
    for name, binary in builds.items():
        started = time.perf_counter()
        for rule in rules:
            fixture = args.fixtures / f"{rule.parent.name}.py"
            subprocess.run(
                [binary, str(fixture), "--lang", "python", "--jobs", "1",
                 "--taint-rules", str(rule), "--taint-format", "json",
                 "--no-graph", "-q"],
                capture_output=True,
            )
        totals[name].append(time.perf_counter() - started)
for name, runs in totals.items():
    print(f"{name}: {len(rules)} fixtures, runs {[round(run, 2) for run in runs]}, "
          f"median {statistics.median(runs):.2f}s")
