# Adversarial review: cgg taint PR, v5

You are the adversarial reviewer of a pull request that adds opt-in interprocedural taint analysis for Python to cgg, a Rust call-graph CLI. Two earlier review rounds by another model exist. Your job is to **break the PR and its claims**, not to praise it. Every claim you make must come with evidence you produced: a command you ran, its output, or a file and line.

## Where everything is (all paths relative to <repo>/.scratch)

- `cgg-pr/`: git worktree with the PR applied but uncommitted (`git diff origin/main` is the PR). **Read-only for you. Do not edit, format, stage or build inside it with its own target dir.**
- `pysa-bench/taint-pr-v5.patch`: the exact patch (SHA-256 `31ebee05…cd64`), meant to apply to a clean `d66e380` (`cgg-main/` is a clean checkout of that).
- `pysa-bench/PR_DRAFT.md`: **the PR description under review.** Every number and claim in it is a target.
- `pysa-bench/KIMI_REVIEW.md`, `pysa-bench/KIMI_REVIEW_2.md`: earlier reviews. Do not just re-run their probes and report that they pass; the author already did that and then fixed the engine against them, so they are no longer independent.
- Binaries, all release builds:
  - v5 (this PR): `cgg-pr-target/release/cgg`
  - v3 (an earlier PR revision): `cgg-pr-target-v3/release/cgg`
  - upstream main: `cgg-pr-target-main/release/cgg`
- Core code: `cgg-pr/crates/cgg/src/taint/engine.rs` (~7,900 lines) and `cgg-pr/crates/cgg/src/taint.rs`. Tests: `cgg-pr/crates/cgg/tests/taint.rs`. User docs: the taint rows of the CLI flag table and the Limitations section of `cgg-pr/README.md`.
- Probe runners, as examples of the harness shape: `pysa-bench/kimi-probes/probe.py BIN` and `pysa-bench/kimi-probes-2/probe2.py BIN`. Pathological inputs: `pysa-bench/kimi-probes-2/pathology/`.
- Pysa corpus runner: `python3 pysa-bench/run-pysa-corpus.py --fixtures pyre-check/source/interprocedural_analyses/taint/test/integration --out <dir> --cgg-bin <bin> --jobs 8`, run from `.scratch`. Published v5 results: `pysa-bench/pr-rebased-corpus-v5/` (`summary.json`, `results.tsv`, `reports/<fixture>/`).

Typical invocation:

```text
cgg-pr-target/release/cgg FILE.py --lang python --jobs 1 \
  --taint-source '(^|\.)source$@return' --taint-sink 'sink$@#0' \
  --taint-format json --no-graph -q
```

The JSON has `findings` and `stats` (`complete`, `converged`, `truncations`).

If you need to build, copy the worktree elsewhere first, or use `CARGO_TARGET_DIR=<scratch>/astra-target`. Never write into `cgg-pr-target`.

## What v5 claims (attack these first)

1. **Typed per-path exits.**
   - `return`, `raise`, `break` and `continue` are recorded as typed exits, and `finally` runs once on the join of the normal path and the pending exits.
   - Pending exits are re-emitted with the post-`finally` environment, or discarded if the `finally` returns or raises.
   - A bare `raise` re-raises the active exception, and `raise X from Y` sets `__cause__` and `__context__`.
   - Loops iterate to a fixed point within an 8/4/2 pass budget by nesting depth, and running out is counted as `loop_passes`.
2. **Deferred coroutines.**
   - Calling an `async def` returns a deferred value; its body, with its sinks and mutations, runs only on `await` or `async for`.
   - `await` returns the full value: taint, types and callables.
   - Unknown callees, such as `gather` and `create_task`, carry an await projection of their coroutine arguments.
3. **Must/may aliases.**
   - `b = a` is a must-alias.
   - Diverging joins produce may-aliases: writes are weak on every target, and reads are the join of the targets.
   - Rebinding a root hands its targets on to the names that aliased it, which covers `nonlocal` and walrus rebinding.
4. **Closure cells and defaults.**
   - A closure passed as an argument snapshots the caller's environment at the call.
   - Defaults are evaluated at definition (`def` and `lambda`).
5. **Other fixes.** Attribute shadowing and `del`; repetition (`xs * n`); a splat may bind any later parameter; `with` calls `__enter__`/`__exit__` on the manager object; the comprehension walrus is strong only when the comprehension certainly runs.
6. **Completeness accounting.** "Every round-2 silent cutoff is now counted", and `stats.complete` covers the caps only.
7. **Numbers in `PR_DRAFT.md`.**
   - The corpus table: 717/796 line matches, 729 callable, 751 pairs, 5,799 findings, 901 unique records.
   - The per-fixture explanations for `closure`, `context_manager` and `decorator`.
   - Speed: v3 1.28 s against v5 1.34 s over 132 fixtures, plus the pathology table.
   - Probe scores: 161/161 and 100/103.
   - Graph A/B: byte-identical to main.
   - Test counts: 2,201 workspace tests and 53 taint tests.
   - Patch size: +10,742/−10.

## What to do

1. **Write fresh probes** under `pysa-bench/astra-probes/`: at least 80 small Python programs, each a positive (`_pos`, must report) or negative (`_neg`, must not report) case, with a runner `astra-probes/probe3.py BIN` like the earlier ones. Concentrate on:
   - interactions *between* the new mechanisms: aliases through `finally` and through loops; coroutines awaited inside `try` or `finally`; closures capturing aliased names; defaults that are aliases; may-aliases inside async code; re-raise across nested handlers; generators and `yield from`; class-level and global state; recursion through deferred coroutines;
   - precision regressions: the new may-alias and weak updates should not create false positives where Python clearly cannot flow;
   - termination and cost: combinatorial `finally` nesting, alias fan-out at joins inside loops, deep `await` chains, many closures. Report wall time, and any blowup, hang or panic.

   Check every probe's expectation by reasoning about real Python semantics, and run it under `python3` where that helps. Score v5, v3 and main where meaningful.
2. **Reproduce or refute the numbers** in item 7 yourself: corpus run, probe runners, patch apply-check and stats, timings. Any number you cannot reproduce is a finding.
3. **Read the code** for the four representation changes, and hunt for unsoundness, double counting, unbounded growth, lost exits, wrong environment at re-emission, stale deferred arguments, may-alias leaks across functions, and silent `.take()`, `truncate` or early-`break` cutoffs that are not counted.
4. **Audit the honesty of `PR_DRAFT.md` and the README.** Look for overclaims, numbers without method, and caveats that understate what is missing. A specific target: is it fair for the draft to describe v5 as having resolved round-2 items 1–9 and 11?
5. **Check the tests:** do the 9 new tests in `tests/taint.rs` actually pin the behaviour they are named after? Would a plausible regression slip past them?

## Output

Write `pysa-bench/ASTRA_REVIEW.md` with these sections:

- **Verdict:** blocking or not, in one paragraph.
- **Reproduction table:** each claimed number, with reproduced / not reproduced / partially, and the command you used.
- **Defects:** a table of id, severity (blocker / major / minor), mechanism, minimal repro (file in `astra-probes/`), expected vs actual, and a suspected code location (file:line).
- **Probe scores:** v5, v3 and main, per category.
- **Performance and termination findings,** with timings.
- **Draft and README honesty findings,** quoting the text.
- **Test-suite gaps.**
- **Top 5 things to fix before merge,** ordered.

Be concrete and terse. Do not speculate without labelling it `[INFERENCE]`. Do not modify anything outside `pysa-bench/astra-probes/`, `pysa-bench/ASTRA_REVIEW.md` and your own scratch dirs (for example `.scratch/astra-*`). When done, reply with the verdict paragraph and the defect table.
