# Evidence for the Python taint-analysis PR

This branch holds the experiment record behind the pull request that adds
`--taint-*` to cgg. It is not meant to be merged: it holds the reviews,
the probe programs and their runners, the corpus results for every
revision, the revision patches, and the timing scripts, so that every
number in the PR description can be checked or re-run.

Local paths were replaced: `<scratch>/` is the directory these
experiments ran in, and `<repo>/` the cgg checkout.

## Builds

Every revision is `d66e380` (upstream `main`) plus one patch from
`patches/`:

| Revision | Patch | Notes |
|---|---|---|
| v3 | `taint-pr-v3.patch` | first PR draft |
| v4 | `taint-pr-v4.patch` | after review round 1 |
| v5 | `taint-pr-v5.patch` | typed exits, deferred coroutines, may-aliases, closure snapshots (after round 2) |
| v6 | `taint-pr-v6.patch` | held objects, shared closure variables, deferred-value fixes (after round 3); the PR |

```sh
git worktree add ../cgg-v6 d66e380 && cd ../cgg-v6
git apply <evidence>/patches/taint-pr-v6.patch
cargo build --release -p cgg
```

## Reviews

| File | What it is |
|---|---|
| `reviews/KIMI_REVIEW.md` | Round 1, Kimi k3.1 Pro, adversarial review of v3 (161 probes) |
| `reviews/KIMI_REVIEW_2.md` | Round 2, Kimi k3.1 Pro, review of v4 (103 new probes) |
| `reviews/astra-brief.md` | The prompt given to round 3 |
| `reviews/astra-static-findings.json` | Round 3, GPT-6 Astra, read-only pass on v5 (15 findings) |
| `reviews/ASTRA_REVIEW.md` | Round 3, GPT-6 Astra, executed review of v5 (108 probes, reproduction of every PR number) |

## Probe suites

Each runner takes the path of a cgg binary. A probe is a small Python
program; `_pos` must produce a finding and `_neg` must not.

| Suite | Runner | v3 | v4 | v5 | v6 |
|---|---|---|---|---|---|
| Round 1 (161) | `probes/round1-kimi/probe.py BIN` | see round-1 review | 161 | 161 | 161 |
| Round 2 (103) | `probes/round2-kimi/probe2.py BIN` | 48 | 65 | 100 | 100 |
| Round 3 (108) | `probes/round3-astra/probe3.py BIN` | 56 | — | 67 | 96 |
| Round 3 read-only, reproduced (17) | `probes/round3-astra-readonly-repro/run.py BIN` | — | — | all 15 defects reproduce | 17 |

The probes run with
`--taint-source '(^|\.)source$@return' --taint-sink 'sink$@#0'`.
Astra checked every round-3 expectation by running the program under
CPython (`probes/round3-astra/oracle.py`, `oracle-results.json`).

Round 1 needed two corrections, recorded in
`probes/round1-kimi/probe.py`:

- `closure_late_binding_pos` expected a flow Python does not have.
- The probes had used the selector `source$`, which also matched
  `asource()`; they now use `(^|\.)source$`.

The 12 round-3 probes v6 still fails, and the 3 round-2 probes, are each
named in the PR's *Limitations* section with the reason.

Pathological inputs (deep `finally`, alias chains, wide branches, await
chains, closure fan-out) are in `probes/round2-kimi/pathology/` and
`probes/round3-astra/performance/`.

## Pysa corpus

pyre-check `d5614e0`,
`source/interprocedural_analyses/taint/test/integration`: 140 fixtures
with 796 expected issues. `corpus/run-pysa-corpus.py` builds one rules
file per fixture from its `.pysa` models and `.models` expectations, then
scores cgg's findings:

```sh
python3 corpus/run-pysa-corpus.py \
  --fixtures <pyre-check>/source/interprocedural_analyses/taint/test/integration \
  --out corpus-run --cgg-bin <cgg> --jobs 8
```

`corpus/v3` … `corpus/v6` hold each revision's `summary.json`,
`results.tsv` (per fixture) and `manifest.json`. v5 and v6 are identical
in every row.

## Timing and default-output checks

| Script | What it measures |
|---|---|
| `perf/fixture_timing.py` | taint wall time over the 132 corpus fixtures, builds alternated, `--jobs 1` |
| `perf/graph_ab.sh` | byte-identity of default mermaid and `--dead-code` JSON between `main` and the PR |
| `perf/perf-compare-v6.md` | `scripts/perf-compare.sh d66e380 3` over a local 488-repository corpus, taint off (the default) |
