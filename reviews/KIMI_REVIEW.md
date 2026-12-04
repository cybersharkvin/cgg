# Adversarial review: opt-in Python taint analysis

## Verdict

**Do not merge as written.** The diff, most headline arithmetic, the opt-in plumbing, the 33 targeted Rust tests, and reproduction of the corpus counts are real. The feature is not yet a reliable Python value-flow analysis: small, ordinary programs produce both false negatives and false positives, several internal caps silently discard facts while reporting `converged: true`, and unconditional control transfers are not respected. The 90.3% figure measures fit to an adapted, output-derived fixture corpus; its fixture-detection implementation and false-positive signal do not mean what the PR text says.

The most important corrections are:

1. add completeness accounting for every silent abstract-domain truncation;
2. model control transfer, object identity, closure binding, variadic packs and async values correctly;
3. fix the benchmark scoring labels and stop treating the three negative-fixture hits as a false-positive measurement;
4. update the README limitations, generated README regions and mandatory changelog/performance material before push.

## Scope and reproduction

Reviewed `taint-pr-v3.patch` (`ce09695683…21ab7`) against `d66e380`. The supplied release binaries have SHA-256 `f88518ad…cce0` (PR) and `4782b3cc…bfc2` (main). I did not alter the worktree or supplied result directories. Scratch programs and JSON outputs are under `/tmp/kimi-review/`; this document is the only requested persistent output.

Unless a row says otherwise, probes used this command (`PR` is the PR binary), with `def source(): return input()` and `def sink(x): pass` added to each small program:

```sh
PR FILE --lang python --jobs 1 \
  --taint-source 'source$@return' --taint-sink 'sink$@#0' \
  --taint-format json --no-graph -q
```

“P” means a finding should exist; “N” means no finding should exist. Every count below is the observed length of `.findings`, not an inference from source inspection. `run-pysa-corpus.py` was also rerun against `/tmp/kimi-review/recorpus`; it reproduced every corpus summary number and all 132 `report.json` plus 132 `rules.json` files byte-for-byte.

## 1. Claim-by-claim verdict table

“Unverifiable” here means the supplied materials do not prove the assertion; it does not mean the assertion is false.

### Provenance, API and pipeline

| Claim | Verdict | Evidence | Correction |
|---|---|---|---|
| Base is `d66e380`, seven commits past `v0.15.0`; patch hash and uncommitted state are as stated | **holds** | `git rev-parse`, `git log v0.15.0..HEAD`, and `sha256sum` match | None. |
| 16 files, +8,988/−0; 7,934 taint-module lines, 775 tests, 279 other lines; per-file +line counts and stated purposes | **holds** | `git diff origin/main --stat`; `wc -l`; per-file `--numstat` gives 179 plumbing lines, 80 Python-binding lines, 2 manifest lines, 9 README lines and 9 library-API-test lines | None. |
| Six CLI taint flags, Rust API, four Python keywords, `Graph.taint`, `Graph.taint_text`, text/JSON reports | **holds** | `cgg --help`; `options.rs`, `taint.rs`, `emit.rs`; four keywords occur in both `_cgg.pyi` and `cgg-py/src/lib.rs` | Python runtime behavior remains unverified below. |
| `cgg.taint.v1` JSON and text blocks containing `path:line`, rule, source, sink, callable and trace have the advertised shape | **holds** | `TaintReport`/finding/step structs and `render_text` in `taint.rs:28-98`; JSON probes parsed with that shape | Schema completeness still needs the cap metadata discussed below. |
| Saved graphs with taint are refused | **holds** | Actual replay exited 1: “needs source expressions and argument values…” | None. |
| Only `analyze_in_pool` calls `taint::analyze`; the listed subsequent calls and 24-edge/16-file/234-seed self-analysis excerpt are correct | **holds** | Rebuilt both quoted cgg self-analysis commands from the PR binary; output matched the excerpt and listed call chain | None. |
| Taint is opt-in and off by default | **holds** | Both source and sink are empty by default; `lib.rs:2060-2079` bypasses analysis; running without flags produced no taint output | None. |
| With taint off there is “no extra work” / “zero cost” | **overstated / unverifiable** | There is validation in `lib.rs:223-232` and the additional branch at `lib.rs:2060`; no direct overhead microbenchmark or binary-size measurement was run. The PR itself labels the final one-branch claim inference | Say “no reparsing or taint fixed-point work; only option validation and branching.” Do not claim literal zero work. |
| Default graph and dead-code behavior is unchanged | **holds, qualified** | On a small identical input, main and PR Mermaid and `--dead-code` JSON were byte-identical. Their normalized JSON graph/dead-code content also matched; timed JSON bytes differed only in `parse_ms`/timings. Retained 140-fixture graph comparison has zero added/dropped edges | Restrict byte-identity to the compared Mermaid/dead-code artifacts or strip timing fields. The full 5,158/20,058-line A/B was not independently reproduced on this patch. |
| Taint runs after `dedup_edges`, before output filters, on the complete graph | **holds** | `lib.rs:1440,1494,2060-2091`; a finding survived `--filter 'does-not-match'` | “Complete” still inherits parser/resolver limitations. |
| Python is reparsed only with taint on; union-find selects source-and-sink components | **holds** | `taint.rs:659-711,771-907`; code comment at `lib.rs:2057-2059` | None. |
| Summaries carry returns, parameter mutations and parameterized sink hits; weak whole-parameter updates are used | **holds as an implementation description** | `engine.rs:778-851`, `5535-5727`, `5911-6013` | This does not imply alias-correct mutation; counterexamples below. |
| DFS postorder plus dependent worklist, with budget `12 * units + 16` | **holds** | `engine.rs:1544-1565`; all units are eventually dequeued or marked incomplete | This budget is separate from the undisclosed value-domain caps. |
| Exhausting that budget gives `converged: false` and an `INCOMPLETE` limitation; all 132 reports converge | **holds** | `taint.rs:407-417,429`; all 132 current reports have `converged: true` | Add separate completeness flags for label/field/callable/mutation/hit caps. |
| All rules share one summary set; trace strings are materialized lazily; findings use the outer join call site | **holds, qualified** | `engine.rs:143-276` deduplicates selectors and shares summaries; `first_trace` materializes witnesses for findings. Probes reported the caller site | Witness nodes/steps are still constructed during propagation; phrase this as “trace vectors/strings materialized for findings,” not “no trace work until reporting.” |
| Rule ids, ordered transforms, sanitizer roles, partners, literal/global selectors, ports and top-level TITO are implemented | **holds** | `engine.rs:51-116,188-344`; parser rejects unknown JSON fields and invalid TITO ports | Port typo handling has a separate defect below. |
| Constructors, callable values, dispatch, properties/string conversion, global types/callables and unknown-call TITO are modeled | **holds that implementations exist; overstated as semantic coverage** | These code paths and basic tests exist, but callable cap, closure, class-attribute, async and container probes fail below | Enumerate measured support, not a blanket suggestion of correct Python semantics. |
| Container methods `update`, `pop`, `get` and “others” are modeled | **overstated** | Basic `update`/`pop`/`get` probes passed, but `xs *= 2`, splat copies, unpack-overwrite and alias mutations fail | Publish a closed method/operator list and add overwrite/alias tests. |
| Closures, higher-order calls and decorators work to depth 3 | **overstated** | Inline depth is capped at 3 (`MAX_INLINE_DEPTH`) and simple decorator probes passed; closure snapshots give both an FN and FP | Say “limited inlining,” and fix late binding before claiming closure semantics. |
| Dynamic edges are local to taint and graph object/output is unchanged | **holds** | `augment_dynamic_edges` returns a side index; `execute_with_filters` then forwards `extra_edges`; no-taint A/B had equal Mermaid | None. |
| Sanitizer-only and half-specified configurations now error | **holds for CLI/Rust path; Python runtime unverified** | Both CLI cases exited 1 with the promised messages; a targeted Rust test covers library validation | None. |
| README checks both synopsis and flag table | **holds statically** | `scripts/docs-check.py:34,55,347` checks both; all six flags occur in both README locations | This does not prove the rest of README is fresh or accurate. |

### Verification claims

| Claim | Verdict | Evidence | Correction |
|---|---|---|---|
| All listed verification ran on `d66e380` + this exact patch | **unverifiable from retained artifacts** | `pysa-author-standard-final-v2/provenance.json` names base `8cadd733` and candidate `9d355912…`, not this patch. Its engine/report lack the new convergence fields. The current reviewed binary is `f885…`, not retained `1d9e…` | Separate current-targeted checks from historical full-harness artifacts; record commit, patch hash and binary hash for each verification run. |
| Workspace: 2,181 tests passed | **unverifiable** | No retained log; I did not run the prohibited full workspace suite | Supply the CI log and rerun this exact tree before merge. |
| Targeted taint suite: 33 passed, 25 old + 8 new, two placement updates | **holds for 33 passing** | I ran `cargo test -p cgg --test taint` with `CARGO_TARGET_DIR=/tmp/kimi-review/target`: **33 passed, 0 failed**. Current file has 33 `#[test]` functions; the earlier patch has the stated earlier suite genealogy | These 33 tests miss all counterexamples below. |
| Clippy clean; rustfmt clean; docs-check exit 0; markdownlint clean | **unverifiable** | No logs and these checks were not rerun | Supply CI output. `docs-check` cannot establish the generated README freshness shown below. |
| Maturin + pytest: 40 passed, including dict/CLI parity | **unverifiable** | `test_analyze.py` contains 40 test functions and a parity test, but I did not build the extension or run pytest | Supply the pytest log. Static parity of keyword names holds. |
| Full-tree Mermaid (5,158 lines) and crates Mermaid (20,058 lines), plus dead-code JSON, are byte-identical | **unverifiable for those exact current-patch artifacts; supported in a small A/B** | No matching current-patch full-tree artifacts were supplied. My small Mermaid and dead-code outputs matched exactly | Provide hashes/artifacts and their binary provenance. |
| Current corpus rerun reproduced every table count | **holds** | My independently executed current rerun reproduced every field in `pr-rebased-corpus/summary.json` | None. Native timing still was not rerun after rebase. |
| Determinism: 1,451 files, two runs, zero mismatches | **holds historically; current reports also deterministic in my rerun** | Supplied older run says 1,451/0. Independently, 132 current reports and 132 current rule files were byte-identical across retained and fresh runs | Keep command metadata out of byte comparisons; it contains output paths that legitimately differ. |

### Corpus and benchmark claims

| Claim | Verdict | Evidence | Correction |
|---|---|---|---|
| Corpus is pyre-check `d5614e0`, 140 fixtures, 796 expected issues, 106 positive / 34 negative | **holds** | Fixture count and both summary JSONs | None. |
| Adapter converts `.pysa` and `.models` into one rules file per fixture; cgg runs once per fixture | **overstated** | Conversion exists, but current summary records **1,184 rule runs and only 132 cgg invocations for 140 fixtures**; eight fixtures have no supported invocation | Say “one combined rule file per supported fixture, at most one cgg invocation per fixture.” |
| Each finding is matched to an expected issue by callable/line | **false as a description of all findings** | `finding_sites` adds the finding root **and every trace step** (`run-pysa-corpus.py:750-755`). Matching asks whether *any* finding touches an expected site; 5,902 emitted findings need not match anything | Call this an expected-issue recall score using any trace site. If sink-site accuracy is intended, inspect actual sink steps too. |
| Before is upstream main | **holds only as background; not the table’s baseline** | Main has no taint. The numeric “before” is candidate `taint-candidate-final.patch`, not main | Keep the explicit previous-branch label; do not imply a main-versus-PR recall delta. |
| Before/after use the same adapter | **false for the retained runs** | Comparing matching rule keys: source selectors changed in 7 runs, sinks in 31, sanitizers in 105, partners in 19, approximations in 54, across 20 fixtures | Say “same corpus with an evolving adapter,” or rerun controlled comparisons. |
| Positive fixtures with ≥1 matched issue: 89 → 103 of 106 | **numbers hold; metric label is false** | The implementation is `sum(row["cgg_findings"] > 0)` (`:913-915`), not matched-issue count. In this snapshot both definitions happen to select the same 89/103 fixtures, but they are not equivalent | Either fix the implementation to `issue_callable_matches > 0` or label the row “positive fixtures with any cgg finding.” |
| Expected issues matched by callable: 504 → 730 | **holds as adapter-defined** | Old/current summary JSONs; current `expected_issues_callable_matched = 730` | Qualify “using any trace step and at least one adapted kind pair.” |
| Expected issues matched by line: 448 → 719; 90.3% | **arithmetic holds; metric is broader than a sink hit** | 719/796 = 90.3266%. Any trace step counts. Rescoring pair observations with only finding-root sites reduced 753 to 748; excluding source-only sites reduced it to 750 | Label it “any-trace-site golden-fixture line recall,” not general detection accuracy. |
| Expected kind/line pairs: 477 → 753 of 834 | **holds as adapter-defined** | Both JSONs; 753/834 = 90.29% | Keep pair-observation denominator distinct from 796 issue identities. |
| cgg findings emitted: 3,655 → 5,902 | **holds, but weak evidence** | Both JSONs. Ignoring adapted rule ids, the current reports contain 1,098 unique flow records (and 914 unique callable/line records), so 81.4% of raw findings repeat a flow under a different adapted rule | Do not use the raw count as independent findings, precision or coverage evidence; report deduplicated flow identities too. |
| Negative fixtures with any finding: 5 → 3 (`pytest`, `unittest`, `skip_analysis`) | **holds as a string/count match; not a false-positive signal** | Current rows have 14, 14 and 21 findings. Pytest/unittest sources explicitly say “Expected False Negative”; skip-analysis models use `@SkipAnalysis`. These are flows Pysa deliberately skips or misses, not three demonstrated cgg FPs | The claimed “only false-positive signal” is effectively no signal. Triage every negative-fixture finding against source semantics and model skip-analysis parity separately. |
| Unsupported adapter rule runs: 24 → 18 | **holds** | Both summary JSONs | Also state how many fixtures/expected observations this excludes from execution. |
| Three missed positives are `conditional`, `graphql_callees`, `missing_type` | **holds, stronger than claimed** | All three have expected issues and zero cgg findings, hence zero matched issues | None. |
| Regressions: model_shaping 6→4; typed_dict 11→8; unknown_callee 3→2 | **holds** | Rescored old/new rule reports by expected issue identity; these are the only line regressions | TypedDict loses two lines annotated Pysa FPs **and one true-positive line (46)**; say that explicitly rather than only “mostly false positives.” |
| Native whole-corpus taint wall 15.71 s → 2.33 s, ~6.7× | **holds as two bundled end-to-end measurements** | Seven samples each in the two `performance/summary.json` files; ratio 6.731 | Adapter and engine changed. This measures the combined rework, not an isolated engine optimization. Do not extrapolate repository-wide performance. |
| Pysa whole corpus 1,704 s once; cgg median 26.4 s (26.17–26.95) over five | **holds numerically** | Pysa `total_wall_s=1704.2996`; cgg five samples, median 26.4017 | Keep the “indicative only” label; use matched medians/distributions if making a per-tool comparison. |
| Pysa per fixture median 12.0 s (11.46–20.36); cgg ≈0.19 s | **Pysa holds; comparison is inconsistent** | Pysa min/max match. cgg’s 0.1886 is whole-corpus time / 140, i.e. a mean including adapter overhead and eight skipped invocations, not a per-fixture median | Report cgg’s per-fixture median and distribution, or label 0.19 “whole-corpus amortized mean.” |
| Pysa 0 analyze failures / Pyrefly nonzero on 53; cgg zero failures; issue-count equality on 136/140 | **holds as narrow counts** | Timing summary: `analyze_failures=0`, 53 nonzero Pyrefly/Pysa exits, 782 actual Pysa issues vs 796 golden issues; cardinality equality is 136 fixtures | Count equality is not issue identity. Golden expectations describe fixture intent, not this Pysa 0.10/Pyrefly run. Pyrefly type-checking work has no cgg equivalent. |
| Both tools under emulation; cgg ~11× slower than native; Pysa used three workers, cgg one | **numerically consistent; execution environment not independently rerun** | x86-64 ELF cgg and arm64 native artifacts exist; 26.4017/2.3345=11.31; harness passes `--jobs 1` | Retain container/QEMU metadata and per-tool worker logs with the timing result. |
| “This comparison is not a speed claim” | **holds as a disclaimer** | The PR names startup, one Pysa sample, emulation and worker differences | Add the mean-versus-median and Pyrefly-work differences above. |
| Overfitting, output-derived rules, untriaged precision, unsoundness, Python-only scope, no held-out set | **holds, but the failure list is materially incomplete** | Explicit admissions are in PR_DRAFT; probes below add basic control-flow, alias, closure, async, exception, variadic, class-attribute and cap incompleteness | These are not merely dynamic/advanced Python limitations. Document bounded abstractions and supported execution semantics precisely. |
| Release perf/Windows/benchmark scripts were not run | **unverifiable but no contrary artifacts supplied** | No corresponding outputs are present | Provide CI artifacts or leave them as unrun gates. |
| No changelog yet; adding one with Performance is optional maintainer preference | **false under the repository’s own contract** | `.claude/skills/push/SKILL.md:211-217,235-237` says every entry and Performance block are mandatory/no exceptions | Add the entry and measured block before push; “if maintainers prefer” must be removed. |
| Node bindings do not expose taint; Python parity only is gated | **holds** | No taint names in `crates/cgg-node`; `docs-check.py` audits `cgg-py` kwargs | Call out this API asymmetry in release notes; do not imply all bindings have parity. |

## 2. Correctness attacks

### Coverage summary

The two generated suites made 156 executions (`probe-results.json` and `probe-results2.json`), followed by focused cap, sanitizer-boundary, exception-object and unreachable-code probes. Passing cases matter: ordinary if/else joins, loop propagation/overwrites, basic try/except paths, direct arguments, instance fields and inherited methods, simple/factory decorators, ordinary comprehensions, direct/nested/joined f-strings, walrus in `if`/`while`, direct and mutual recursion, and ordinary sanitizer placement behaved as expected. The failures below are therefore specific counterexamples, not a claim that every construct fails.

| Area | Minimal probe under `/tmp/kimi-review/probes/suite/` | Expected → observed | Defect |
|---|---|---:|---|
| Return control flow | `after_return_neg.py`: `return; sink(source())` | N → **1** | Statements after unconditional return execute. `exec_try` also joins all returns, so control-flow termination must be fixed together. |
| Raise control flow | `after_raise_neg.py`: `raise ValueError(); sink(source())` | N → **1** | Unreachable statements after raise execute. |
| Loop control flow | `after_break_neg.py`: `break; sink(source())` | N → **1** | Statements after break execute. Similar handling is absent for continue. |
| Finally override | `finally_return_override_neg.py`: `try: return source(); finally: return ""` | N → **1** | The first return survives even though finally overrides it. The reverse source-in-finally case passed. `engine.rs:3454-3500` simply executes finally and merges accumulated returns. |
| List alias FN | `alias_list_element_pos.py`: `a=[""]; b=a; b[0]=source(); sink(a[0])` | P → **0** | Copies do not share mutable heap identity. Same failure for dict fields, object attributes and method mutation through an alias. |
| Aliased clean overwrite FP | `alias_clean_through_other_neg.py`: mutate `b`, then clean through `a`, then `sink(b[0])` | N → **1** | Strong update through one name does not update the same object through its alias. |
| Dict unpack order | `dict_unpack_overwrite_neg.py`: `left={"x":source()}; right={**left,"x":""}; sink(right["x"])` | N → **1** | `eval_dict` unions fields for both dict splats and later writes (`engine.rs:4039-4065`) instead of replacing earlier values. |
| List splat copy/overwrite | `list_splat_overwrite_neg.py`: `right=[*left]; right[0]=""; sink(right[0])` | N → **1** | Splat copy retains taint after the copied element is strongly overwritten. |
| In-place list repetition | `container_list_imul_pos.py`: `xs=[source()]; xs *= 2; sink(xs[1])` | P → **0** | Repetition does not copy/merge element taint across the resulting sequence. |
| Exception object binding | `exception_object_str_e_pos.py`: `raise Problem(source()); except Problem as e: sink(str(e))` | P → **0** | Handler binding drops exception payload flow. `execute_try` branches handler environments but does not bind a thrown value. Direct `sink(e)` also returned 0. |
| Class attributes | `class_attribute_via_instance_pos.py`: `Box.value=source(); sink(Box().value)` | P → **0** | Class-owned fields are not propagated to direct or inherited instance reads. Inherited variant also returned 0. |
| Closure late binding FN | `closure_late_taint_pos.py`: `x=""; f=lambda:x; x=source(); sink(f())` | P → **0** | Lambda captures `Rc::new(self.env.clone())` at definition (`engine.rs:3995`), unlike Python’s late-bound cells. |
| Closure late binding FP | `closure_late_clean_neg.py`: `x=source(); f=lambda:x; x=""; sink(f())` | N → **1** | Same stale snapshot in the opposite direction. Nested-return snapshots (`on_return`) have the same model risk. |
| `*args` forwarded to sink | `args_variadic_sink_star_pos.py`: `forward(source())`, with `forward(*args): sink(*args)` | P → **0** | Splat/packed argument paths are not substituted to the real sink parameter. |
| `*args` iteration | `args_variadic_iteration_pos.py`: `forward(*args): for arg in args: sink(arg)` | P → **0** | Packed positional content is lost before the sink summary reaches the caller. |
| `**kwargs` expansion | `kwargs_sink_expansion_pos.py`: `forward(**kwargs): sink(**kwargs)` | P → **0** | `CallArgs.dsplat` contributes to generic all-taint but is not materialized for sink port positions (`CallArgs.at`, `port_positions`). |
| Async context manager | `async_with_pos.py`: `async def __aenter__: return source(); async with Manager() as x: sink(x)` | P → **0** | `enter` resolves only `__enter__`; there is no `__aenter__` path anywhere in the engine. |
| Un-awaited source | `async_unawaited_source_neg.py`: `async def asource(): return source(); sink(asource())` | N → **1** | Async invocation is evaluated synchronously even without await. Merely creating a coroutine does not run its body. |
| Un-awaited identity | `async_unawaited_identity_neg.py`: `sink(identity_async(source()))` | N → **1** | Same return-value/coroutine conflation. |
| F-string format spec | `fstring_format_spec_pos.py`: `sink(f"{value:{source()}}")` | P → **0** | Format-spec expressions are evaluated then discarded; only the first interpolation value contributes to the result (`string_parts`). |
| Walrus comprehension scope | `walrus_comprehension_leak_pos.py`: `values=[(y:=source()) for _ in range(1)]; sink(y)` | P → **0** | Comprehension evaluation restores the whole saved environment. Python assignment expressions bind in the containing function scope. |

### Hidden truncation: both FNs and FPs with no warning

`engine.rs:32-43` sets caps including 96 labels, 48 fields, 8 callables, 4 types, 6 operations, 1,024 hits, 256 mutations and 16 indexed positions. Several paths silently return `false` on overflow (`Taint::insert`, `Summary::add_hit/add_mutation`) or widen an overflowed field into the whole value (`Value::field_mut`). This is separate from access-path depth and fixed-point convergence.

Observed cap probes (`/tmp/kimi-review/probes/caps/`, multi-rule JSON files alongside each program):

| Probe | Correct result | Observed | Reported status |
|---|---|---|---|
| 100 independent rule/source labels added then sunk | 100 rule findings | **96** | `converged: true`; no label-cap limitation |
| Nine callable alternatives, ninth returns `source()` | 1 finding | **0** | `converged: true`; no callable-cap limitation |
| Dict with 60 keys, tainted `k59`, clean `k0` | exactly the `k59` finding | **2**, including clean `k0` | `converged: true`; no field-cap limitation |
| List with 20 positions, tainted position 19, clean position 0 | exactly the position-19 finding | **2**, including clean position 0 | `converged: true`; no index-cap limitation |

This makes clean-looking empty/partial JSON untrustworthy. `converged` only means the queue budget was not exhausted, not that abstraction preserved all requested flows. At minimum every cap needs a counter and top-level `complete: false`; lossy drops should widen conservatively rather than disappear. Tests should exercise every cap and verify the emitted limitation, not just counts.

### Sanitizer misuse checks

No incorrect ordinary sanitizer behavior was observed in the focused suite: return sanitization, source-after-sanitization, unrelated taint, single-branch/all-branch cleaning, repeated sanitizers and source-vs-sink scoped sanitizers matched their expected results. Parameter-sanitizer boundary probes also behaved consistently: the sink inside `clean(x)` was suppressed, the return of `clean(x)` was sanitized, but an independent later `sink(x)` on the original caller variable still produced a finding. These are useful regression tests to keep.

However, a malformed positional sanitizer/source/sink port can be silently reinterpreted as part of the regex. For example, `--taint-sink 'sink$@#no'` exited 0 with **zero findings and `converged: true`**. `Selector::parse` (`taint.rs:133-143`) falls back to the whole selector when port parsing fails, producing an impossible regex here instead of an error. Reject an `@#...` suffix that is not a valid nonnegative integer; apply the same rule to sanitizers and TITO selectors.

## 3. Methodology attacks beyond the PR’s existing caveats

1. **The headline fixture-detection metric does not implement its English label.** `positive_fixtures_detected` uses any finding, not a matched expected issue. The current numbers happen to coincide, but a false positive would count exactly like expected detection. Fix and version the scoring schema before comparing future revisions.

2. **Trace-site matching can award credit away from the reported site or sink.** `finding_sites` includes all trace steps. Root-only pair matches drop from 753 to 748; dropping source-only step matches drops 753 to 750. This is not fatal if the intended metric is explicitly “flow touches this expected source/sink location,” so preserve the metric but label it accurately. Also publish a stricter sink-step metric.

3. **The three “negative fixture” hits do not measure false positives.** They are known Pysa misses or `SkipAnalysis` exclusions. Precision therefore remains wholly unmeasured. Deduplicate by semantic flow, then manually label true/false positives on both positive and negative fixtures.

4. **Raw finding counts are highly duplicated.** 5,902 raw findings reduce to 1,098 flows when adapted rule ids are ignored. Some separate Pysa codes legitimately share a flow, so deduplication is not itself a correctness score; it does show why raw count growth is not evidence of independent coverage.

5. **Before/after is an evolving system, not a controlled comparison.** The adapter changed selectors and approximations on 20 fixtures along with the engine. The native 6.7× speedup and recall delta are valid only as bundled historical revisions, with the exact patch/binary provenance recorded.

6. **Pysa and cgg timing aggregates differ.** Pysa’s 12 seconds is a median; cgg’s 0.19 is total adapter-plus-cgg time divided by 140. Pysa also pays Pyrefly type-checking work absent from cgg, and cgg skips eight unsupported invocations. Report per-fixture distributions and the same completed-work set. The draft correctly disclaims a general speed claim but misses these differences.

7. **Current Pysa is not the oracle actually being matched.** Current Pysa emitted 782 issues while golden fixtures contain 796; only issue *cardinality* was compared on 136 fixtures. Scores are golden-fixture matches under conservative adaptations, not equivalence to Pysa 0.10.0 behavior.

8. **Performance claims cannot support the implied zero-off-cost conclusion from this corpus.** The cgg default sums move within a roughly 12% noise floor. Use the mandatory paired `perf-compare.sh` run for the general default-path claim; retain the fixture measurement only as feature-on throughput.

## 4. Code quality, maintainability, schema and release risks

1. **Correctness limits are not represented in `cgg.taint.v1`.** `converged`, `limitations` and stats fail to expose caps that already change findings. Before freezing v1, add structured `complete`/`truncations` data and document whether adding counters, enum values and limitation records is backward-compatible. A text-only limitation is insufficient for automated consumers.

2. **The implementation is unusually concentrated.** `engine.rs` is 6,648 lines with 177 functions; `taint.rs` adds 1,286 lines, against 775 lines of behavior tests. Rules/domain values, summaries/fixpoint, AST execution, call binding/dispatch and rendering are separable. Split them before further feature growth, and promote every probe above into a focused regression test. This is maintainability work, not a substitute for fixing the bugs.

3. **No direct panic/unsafe idioms were found in the new engine.** A targeted search found no `unsafe`, `.unwrap()`, `.expect()`, `panic!` or `unreachable!` in `taint/engine.rs`; malformed JSON, duplicate ids, invalid regexes and invalid TITO ports are handled with `anyhow`. This is good evidence, not a proof against indexing/tree-shape or stack-overflow failures. Keep fuzzing synthesized ASTs and malformed rules.

4. **Runtime recursion and static recursion must be distinguished.** Python recursion/mutual-recursion probes terminated in about 0.007 s each with correct findings. Summary fixpoint budgets and inline depth cap those cases. Conversely `exec`/`eval`/tree walks recurse with syntactic nesting and have no explicit depth budget; deeply nested user syntax is a stack-risk hardening case `[INFERENCE]`, not an observed crash.

5. **Regex compilation is not on the per-call hot path.** Four `Regex::new` sites compile rule selectors/transforms during rule loading; lookup then reuses `Regex`. This requested risk is addressed. Do not move parsing into `matches` while refactoring.

6. **Memory is bounded per abstract value but not proven globally.** Label/field/type/callable/hit caps and a 64-step rendered trace bound common structures. Environments and captured environments are cloned extensively, and summaries cover every analyzed unit. No peak-RSS benchmark was supplied, so no global memory or large-repository latency conclusion is justified `[INFERENCE]` for this risk assessment. Add peak RSS and large-repository measurements to the required perf work.

7. **Output ordering held on exercised inputs.** Findings are sorted and current report/rule artifacts matched across independent executions. This does not prove determinism for all hash-map iteration, but no nondeterminism was observed. Include the cap probes under `--jobs 1` and a larger value in future determinism sweeps.

8. **CLI types couple unrelated output surfaces.** `taint_format` reuses `DeadCodeFormatArg` (`cli.rs:390`). It works for today’s text/json variants, but a future dead-code-only format automatically changes taint CLI grammar. Use a separate `TaintFormatArg` before v1 stabilizes.

9. **README now contradicts itself.** Despite adding the flags, it still says “cgg does no taint tracking” / “there is no taint tracking” around lines 1958, 1995 and 2314, and says there is “no notion of parameter.” Qualify these passages as limits of default call-graph reachability and link to opt-in taint with its explicit bounds. The push contract requires revalidating every limitation.

10. **Generated README regions are stale in the supplied patch.** Running the contract’s self-analysis command produced 421 Mermaid lines versus 418 embedded and added `cgg::taint::analyze`. Current stderr was **6,653 callables, 21,984 edges, 5,973 cross-file**, while embedded stats say **6,383, 20,814, 5,866**. Refresh all required generated regions with the new binary; `docs-check` flag parity does not catch this drift.

11. **The changelog/performance work is mandatory, not optional.** The repository contract says a new CLI flag/output format is MINOR-level additive surface and every changelog entry needs a measured Performance block with no exceptions. Also disclose meaningful analysis limitations prominently because plausible empty/partial findings are otherwise silent.

## 5. Ranked issues and concrete fixes

### Blocking the PR as written

| Rank | Issue | Required fix |
|---:|---|---|
| 1 | Silent abstract-domain drops/widening produce incomplete and overbroad results with `converged: true` | Add overflow provenance/counters to every capped domain; widen on lossy merge where soundness requires it; emit top-level incomplete status and limitations; regression-test 100 labels, 9 callables, field/index/hit/mutation caps. |
| 2 | Unreachable code after return/raise/break executes; finally-return overriding is wrong | Replace fire-and-forget statement execution with structured control outcomes (normal/return/raise/break/continue). Stop unreachable tails, carry raised values into handlers, and apply finally according to Python control-transfer rules. |
| 3 | Mutable aliases do not share state, causing both missed flows and stale-taint FPs | Introduce allocation/object identity with alias-aware path updates, or explicitly sound whole-object widening for every alias write. Test list/dict/object aliases, aliased parameters and cleaning through either name. |
| 4 | Packed `*args`/`**kwargs` lose flows before sinks/iteration | Give packs explicit positional/keyword abstract domains, materialize `*`/`**` into `CallArgs`, and include dsplat positions in sink/sanitizer port selection and caller substitution. Add direct, forward, iterate, sink-star and keyword-name tests. |
| 5 | Closures snapshot values at definition rather than reading late-bound cells | Model captured variables as shared cells or late-binding references with appropriate strong updates at invocation. Test source-before/after definition and cleaning before/after definition, including returned functions and loop closures. |
| 6 | Await/async-with semantics yield un-awaited FPs and async-context FNs | Represent coroutine/awaitable results distinctly; execute/summary-substitute at `await`, not call creation; dispatch async context managers through `__aenter__`/`__aexit__`; cover async for/comprehensions and un-awaited negative cases. |
| 7 | Ordered container construction/copy and class/exception payloads lose or invent flows | Use strong replacement for later dict entries and correct splat-copy updates; model sequence repetition; propagate exception constructor payload into handler bindings; resolve class attributes through class/instance inheritance. |
| 8 | F-string format-spec flows and comprehension-walrus scope are discarded | Include format-spec values in formatted-result taint and merge assignment-expression bindings into the containing function scope while restoring actual comprehension locals only. |
| 9 | Malformed `@#...` ports silently become regex text | Return a validation error for malformed explicit positional ports on sources, sinks, sanitizers and TITO; add CLI/library tests for `#no`, negative indexes and valid regexes containing `@`. |
| 10 | Benchmark labels/negative evidence do not substantiate the PR’s stated metrics | Make fixture detection use matched issue ids; rename any-trace-site scores; publish root/sink-strict variants and deduplicated triaged precision; remove the negative-fixture “FP signal” claim or triage it properly. |
| 11 | Repository publication contract is not met | Update all three stale no-taint README passages, regenerate the six required regions as applicable, add a MINOR-level changelog entry and mandatory measured Performance block. Remove “if maintainers prefer.” |

### Non-blocking but should be tracked

| Issue | Concrete follow-up |
|---|---|
| Engine size and reviewability | Split `engine.rs` by rule/domain/summary/AST/call/resolution responsibilities; table-drive Python builtins and cap accounting; move all current probe fixtures into permanent tests. |
| Verification provenance | Attach exact commit + patch + binary hashes and CI logs for workspace tests, clippy, fmt, docs-check, markdownlint, maturin/pytest and full-tree A/B. Distinguish historical candidate runs from current ones. |
| Static-depth and malformed-input robustness | Fuzz deeply nested syntax and malformed rule files under a bounded stack/time budget; assert an orderly diagnostic rather than a crash. No crash was observed in the supplied probes. |
| Schema/API stability | Split taint/dead-code format CLI enums, publish field/enum compatibility rules, include truncation metadata before downstream users begin consuming `cgg.taint.v1`. |
| Node/Python parity and broad performance coverage | Either implement Node parity or explicitly document the binding difference. Add large-repository RSS/latency, required Windows parity and general corpus benchmarks; none is established by the 140 tiny fixtures. |

## Bottom line

The plumbing and reproducible fixture work are substantive, and the PR is commendably candid about overfitting and output-derived rules. That candor does not cover the demonstrated silent abstractions and errors in basic execution semantics. The right next step is not more tuning against the same fixtures: it is completeness reporting, correct control/data-flow primitives, and independent adversarial regression programs like those above.
