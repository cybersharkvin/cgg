# Adversarial review: Python taint PR v5

## Verdict

**Blocking.** v5 passes **67/108 fresh semantic probes**, versus v3's **56/108**: **23 false negatives, 18 false positives, and 11 regressions from v3**. All 41 mismatches report `complete:true`, `converged:true`, and no truncations; one is a demonstrated **unreported inline-depth cutoff**, not merely an admitted modelling limitation. Python execution confirmed all 108 expectations. The published v5 corpus totals, old probe scores, patch provenance and default-output A/B reproduce, but they do not establish the advertised compositional semantics: live closure/default identities, returned closures through `finally`, full values through task wrappers, ordinary repetition, and nonlocal rebinding still fail. Two cross-function state misses are deliberately included documented-limit controls. The draft's existing “not ready to merge” status is justified; its unconditional “Fixed” rows are not.

### Scope and evidence

- No PR source was modified or built. New files are confined to `astra-probes/`; the targeted test executable used a reviewer-owned temporary directory.
- Paths below are relative to `pysa-bench/` unless stated otherwise. `E:L` means `.scratch/cgg-pr/crates/cgg/src/taint/engine.rs:L`; `T:L` means its `crates/cgg/tests/taint.rs:L`.
- Binary SHA-256: v5 `f0ace856b0b0e9f0f5f71fea849bf4338d60182ecbe208909f49241afc547a30`; v3 `9440d87ac08fbfeda4f11fb0389d9328f9f901711d747444ab84b82e4b7bbefa`; main `4782b3cc261d91c29a01d6b68261d9e9ab164eaf51898ca321ba68fa764a9bfc`. See `astra-probes/provenance.log`.
- `manifest.json` contains 88 independently designed probes; `followup.json` adds 20 directed probes, including four independently proposed static counterexamples. `all.json` is their 108-case union. A separate positive depth control is not scored. Each scored file is `_pos` or `_neg`.
- `oracle.py` executes fresh namespaces with both `flag=False` and `flag=True`, substitutes a concrete source sentinel, and records sink arguments. Results: **88/88 and 20/20**, no exceptions (`oracle-results.json`, `oracle-followup.json`). This confirms these programs' expectations, not general soundness.
- Raw reports and exact commands are retained in `v5-results.json`, `v5-followup.json`, `v3-results.json`, and `v3-followup.json`; `aggregate.json` records combined scores. Commands were run from the repository root unless explicitly shown otherwise.

## Reproduction table

Convenient command notation, from `.scratch`:

```sh
P=pysa-bench/astra-probes
V5="$PWD/cgg-pr-target/release/cgg"
V3="$PWD/cgg-pr-target-v3/release/cgg"
MAIN="$PWD/cgg-pr-target-main/release/cgg"
F=pyre-check/source/interprocedural_analyses/taint/test/integration
```

| Claim | Status and reproduced result | Executed command / evidence |
|---|---|---|
| Clean base `d66e380`; patch `31ebee05…cd64`; apply-check | **Reproduced.** Base `d66e380b001e04a2ded57b24e3a27495d4e4da1f`; full patch hash `31ebee0549b5fdc1c6a54a15bf0b9d1693bc8aec1cf93479365db45c7f89cd64`; apply-check exit 0 | `shasum -a 256 pysa-bench/taint-pr-v5.patch`; `git -C cgg-main rev-parse HEAD`; `git -C cgg-main apply --check "$PWD/pysa-bench/taint-pr-v5.patch"`; `provenance.log` |
| 17 files, +10,742/−10; module 9,272, tests 1,167, other 303 | **Reproduced.** Engine 7,929 + facade 1,343 = 9,272; 10,742−9,272−1,167=303 | `git apply --numstat pysa-bench/taint-pr-v5.patch`; `wc -l cgg-pr/crates/cgg/src/taint.rs cgg-pr/crates/cgg/src/taint/engine.rs cgg-pr/crates/cgg/tests/taint.rs` |
| Self-analysis: 17 files, 285 seeds, 227 engine functions; 51x/8x and 17x/6x edges | **Reproduced** | From `cgg-pr`: `../cgg-pr-target/release/cgg crates/cgg/src crates/cgg-py/src --since origin/main --rollup-by module --exclude-partial '::tests'`; `self-analysis.mmd`, `self-analysis.err` |
| v4→v5: 23 functions added, 4 removed, 44 modified / 67 names | **Partially.** Independent textual function-body comparison found **23 added, 4 removed, 38 modified**. This excludes preceding comments and attributes; the claimed hunk-attribution method is not supplied, so 44 is not independently established | Python extraction of v4 engine addition from `taint-pr-v4.patch`, comparison by function name/occurrence and matching-indentation closing brace; full inventories/method in `function-delta.json`. Do not mistake this textual check for a Rust AST proof |
| pyre-check `d5614e0`; 140 fixtures; 796 issues; 106 positive / 34 negative; 132 cgg runs; 18 unsupported rule runs | **Reproduced**, including 834 expected kind/line pairs; 0 failed runs | `git -C pyre-check rev-parse HEAD`; `python3 pysa-bench/run-pysa-corpus.py --fixtures "$F" --out "$P/corpus-v5" --cgg-bin "$V5" --jobs 8`; `corpus-run.log`, `corpus-v5/summary.json` |
| v5: 102/106 positive fixtures, 729 callable, 717 line, 751 pairs, 5,799 findings, 901 unique records, 3/34 negative fixtures | **Reproduced exactly**; fresh summary equals retained v5 summary; 717/796 rounds to 90.1% | Same corpus command; `python3 pysa-bench/astra-probes/measure.py` independently counts unique `(fixture, callable, path, line)` roots from fresh reports; `unique-count.json` |
| v3: 103/106; 730 callable; 719 line; 753 pairs; 5,902 raw; 914 unique; 3/34 negative | **Reproduced exactly** with current adapter | Same corpus command, `--out "$P/corpus-v3" --cgg-bin "$V3"`; Python set aggregation over fresh reports; `corpus-v3.log` |
| Historical v2 and v4 columns | **Not independently reproduced as executions.** No v2/v4 binary was supplied. Retained v4 summary agrees with its listed 727/716/750/5,790 metrics. Historical adapter changes preclude treating a current-adapter v3 run as v2 evidence | Read retained `pr-rebased-corpus-v4/summary.json`; no new v2/v4 execution claimed |
| Exactly three v4→v5 changed fixtures | **Reproduced against retained v4 output.** `closure`: +2, callable 25→26, line 23→24; `context_manager`: +14, 3→4/3→4; `decorator`: −7, line 29→28 | Python `csv.DictReader` comparison of fresh `corpus-v5/results.tsv` against `pr-rebased-corpus-v4/results.tsv`; all other rows equal |
| Explanations for those three fixtures | **Supported by source and fresh trace sites.** Closure line 378 newly present; manager lines 26 and 58 newly present; lambda-default root moves 444→443. Decorator wrapper is `async def inner` at `decorator.py:150`, returned at 165, called without await at 218 | Read corpus `closure.py:377-385`, `context_manager.py:11-58`, `decorator.py:147-169,218,442-444`; Python extraction of matching fresh/retained finding and trace sites |
| Round-1 161/161 | **Reproduced** | `python3 pysa-bench/kimi-probes/probe.py "$V5"`; `round1.log` |
| Round-2 v5 100/103; v3 48/103; v4 65/103 | **v5 and v3 reproduced; v4 not rerun.** v5's three failures match the draft. Original runner crashes on v3 with `KeyError: 'complete'`; independent loop using identical files/selectors, without accessing that absent field, gives 48/103 | `python3 pysa-bench/kimi-probes-2/probe2.py "$V5"`; same command with `"$V3"` exposes incompatibility; `round2.log`, `round2-v3-adapted.json` |
| Native sequential medians v3 1.28s / v5 1.34s, five runs | **Exact numbers not reproduced.** Own medians **1.5835s / 1.5713s**, ranges **1.5752–1.6077 / 1.5359–1.6866s**; 132 fixtures each; load average 2.51 rather than claimed about 5 | `python3 pysa-bench/astra-probes/measure.py`; already-generated rules, sequential processes, `--jobs 1`, stdout discarded; `timings.json` and `measurement.log`. Timing variation is not itself a semantic defect |
| Five pathology timing rows | **Same inputs completed; exact times not reproduced.** Detailed measurements below | Same `measure.py`; each subprocess has a 4s deadline; `performance-results.json` |
| Main/v5 Mermaid and dead-code JSON byte-identical on both trees | **Reproduced**, same paths/options for each binary | `measure.py`: `BIN TREE --jobs 1 -q`, and `BIN TREE --jobs 1 -q --dead-code --dead-code-format json --no-graph`; commands/hashes in `graph-ab.json`, raw bytes in `graph-ab/` |
| 53 taint tests, 44 old + 9 new | **Count and retained-executable pass reproduced.** Source counts 53 vs 44 in v4 patch; retained executable passed **53/53 in 0.63s**. Not a fresh exact-tree rebuild | `rg -c '^#\[test\]' cgg-pr/crates/cgg/tests/taint.rs`; from repository root, `TMPDIR="$PWD/.scratch/astra-tmp" .scratch/cgg-pr-target/debug/build/cgg/7aae99fe132ce4bd/out/taint-7aae99fe132ce4bd --test-threads 1`; `taint-tests.log`. Executable SHA `66e308dfe490886e679eb3c5514b3a65595a4c3011bf1da9f6fc8cdcac509fed` |
| 2,201 workspace tests passed | **Not reproduced.** No full workspace test run or exact-tree build performed; targeted executable evidence does not establish the aggregate | Only focused command above was run. Publish exact-tree CI logs rather than treating 53 as evidence for 2,201 |
| docs-check exit 0; rustfmt clean | **Reproduced** | `python3 .scratch/cgg-pr/scripts/docs-check.py`; `rustfmt --edition 2024 --check` on the 12 touched Rust files; both exit 0 in `ancillary-checks.log` |
| Clippy no touched-crate warnings; Python 40 passed/parity; markdownlint 0 issues | **Not reproduced.** Clippy/Python build not rerun; `command -v markdownlint-cli2` found no executable | No claim of independent execution. Retain exact-tree logs/artifacts |
| Historical v3 emulated Pysa timings (1,704s/26.4s, 12.0s/~0.19s) and earlier v2/v3 full-harness timings | **Not remeasured**, as the draft itself says. 26.4/140≈0.189 is an amortized mean, not a per-fixture median | Arithmetic only; no new Pysa/emulation execution |

The A/B hashes are: Pysa Mermaid `0170fb9b…788e`, Pysa combined dead-code output `1185739b…bc4`; crates Mermaid `e2d66f94…69c9`, crates combined dead-code output `a2d77e95…c0`. For dead-code the harness compared stdout+stderr, including the report and identical diagnostics; full hashes and byte counts are retained. These checks establish equality on those inputs, not universal default-output equivalence.

## Defects

`P→0` means Python has a concrete source-to-sink flow but v5 reports zero findings. `N→1` means Python cannot pass the source to the tested sink but v5 reports one. All rows with scored programs below have `complete:true`, `converged:true`, `truncations:[]`. Locations are suspected causes supported by source inspection; runtime observations are not inferred. A pair is written as its positive file plus the corresponding `_neg.py` twin.

| ID | Severity | Mechanism | Minimal repro in `astra-probes/` | Expected vs actual | Suspected location |
|---|---|---|---|---|---|
| A01 | **blocker** | Unknown-call callback inline-depth guard silently skips work | `runtime/closure_callback_depth_pos.py`; control `runtime/closure_callback_depth_control_pos.py` | Three nested inline frames: **P→0, complete true**. Removing one frame: **P→1**, also complete true. Python oracle confirms positive | **E:7224-7245**: depth guard has no `else` accounting, unlike E:6484-6486/6599-6602 |
| A02 | major | Returned closure snapshots before `finally` updates its cell | `runtime/finally_returned_closure_pos.py` and negative twin | **P→0; N→1**. `return lambda: x` must observe the subsequent `finally: x = ...` | **E:3991-3994,4356-4358**: pending callable restored unchanged |
| A03 | major | Mutable defaults are value snapshots, not object references | `runtime/closure_default_alias_pos.py`, `runtime/closure_lambda_default_alias_pos.py`, `runtime/containers_dict_default_mutation_pos.py`, `runtime/async_late_mutable_default_pos.py`, with negative twins | **All four pairs P→0/N→1**. Mutation after definition changes the same default list/dict in Python. Negative variants regress from v3 | **E:3873-3880** stores value with `key:None`; **E:702-706** clones stale default |
| A04 | major | Higher-order closure snapshots cease to be shared cells | `runtime/closure_mutate_after_handoff_pos.py`, `runtime/closure_setter_after_capture_pos.py`, with negative twins | **Both pairs P→0/N→1**. `apply` mutates the captured list or invokes a nonlocal setter before calling the getter | **E:5616-5621,6793-6798,6853-6870**: separate environment snapshots/write-back; negative twins regress |
| A05 | major | Unknown-call await projection discards callables/types | `runtime/async_task_callable_pos.py`, `runtime/async_task_typed_pos.py` | **P→0** for `f = await asyncio.create_task(make()); sink(f())` and typed-result method dispatch. Callable case passed v3 | **E:7209-7211 → 832-838**: `awaitable` copies only taint/fields |
| A06 | major | Ordinary `*` never uses the advertised repetition model | `runtime/containers_ordinary_repeat_neg.py` | **N→1** for `sink([source()] * 0)`; Python sink receives `[]`. Count-one positive passes | **E:5416-5433** unions operands; repetition tests exercise only `*=` |
| A07 | major | Nonlocal root rebinding taints a surviving old alias | `runtime/closure_nonlocal_alias_rebind_neg.py` | **N→1**, v3 **N→0**: `a=['']; b=a; inner` rebinds nonlocal `a=[source()]`; `b` must remain clean | **E:6862-6867** passes `strong=false` for root nonlocal write-back; **E:3408-3410** retains alias |
| A08 | major | Exception cause/context contaminates the new exception's message | `runtime/exceptions_cause_not_message_neg.py` | **N→1**, v3 **N→0**: `ValueError('') from Problem(source())`; `str(ValueError)` is `''`, not its cause/context | **E:3764,3773,5354-5376**: fields retain cause/context, string fallback returns unchanged object |
| A09 | major | Callable summary substitution omits new payloads | `runtime/closure_returned_default_pos.py`, `runtime/async_kw_factory_pos.py` | **P→0** for a returned function default bound from `make(source())`, and a deferred keyword argument through a factory; both passed v3 | **E:7064-7114** substitutes receiver/positional fields, not defaults/keywords. Keyword case confirms prior static finding 2; default case extends it |
| A10 | major | Detaching/deleting root destroys identity shared by surviving aliases | `runtime/alias_root_two_survivors_pos.py`, `runtime/alias_del_root_survivors_pos.py`, with negative twins | **P→0/N→1** after `b=a; c=a; a=['']` or `del a`, then writing `b[0]` and reading `c[0]` | **E:1038-1073** copies survivors independently. Independently confirms prior static finding 3 |
| A11 | major | Async generator captures stale mutable arguments | `runtime/generators_async_yield_alias_pos.py` and negative twin | **P→0/N→1** when list changes between creating generator and iterating it | **E:6570-6573,6436-6442**. Independently extends prior static finding 8 to async generators |
| A12 | major | Bare re-raise in `finally` lacks active pending exception | `runtime/exceptions_finally_reraise_pos.py` | **P→0**; outer handler should receive original tainted exception | **E:4353-4355** versus active-stack handling at E:4376-4379. Confirms prior static finding 4 |
| A13 | major | Deferred coroutine drops unknown-splat position | `runtime/containers_splat_async_pos.py` | **P→0** for valid-arity `get(first, second, *rest)` through async variadic forwarder | **E:6568-6573,6437-6439**. Confirms prior static finding 7; unlike T:1123, the runtime call is valid |
| A14 | major | Ordinary generators conflate invocation, yielded values and `yield from` return | `runtime/generators_body_deferred_neg.py`, `runtime/generators_yield_from_return_pos.py` | **N→1** for a generator created then closed without advancing; **P→0** for sink of delegated generator's return value | **E:6634-6646** defers only async definitions; **E:4674-4683** aggregates yielded values but expression returns empty |
| A15 | minor | Clean interprocedural mutation cannot kill old taint | `runtime/async_try_await_alias_neg.py` | **N→1**: awaited `put(b, '')` definitely clears `a[0]` through `b=a`, but old source remains | **E:6945-6966** skips clean summary mutations and applies surviving mutations weakly. Existing conservative-summary precision limitation, not a v3 regression |
| A16 | minor | Documentation/provenance overstates resolution and exact validation | No Python repro; `PR_DRAFT.md:142,150,156-165,285-295` and README:2323-2325 | A01 disproves exhaustive cap accounting; A02–A13 refute broad “Fixed” labels. 2,201/40 test execution claims and exact timings were not independently established | Draft and README locations cited; detailed reproduction qualifications above |

### Disclosed-limit controls and scope qualifications

These additional scored failures must not be sold as undisclosed new blockers:

- `state_class_cross_function_pos.py` and `state_global_cross_function_pos.py`: **P→0**, explicitly admitted at draft:243. Both negative controls pass.
- `alias_callee_survivor_pos.py` / `_neg.py`: **P→0/N→1** after a callee aliases and rebinds its parameter; draft:242 explicitly excludes aliasing through parameters inside callees. E:3419-3425 only records mutations against unassigned owner parameter roots.
- `finally_alias_return_pos.py` / `_neg.py`: **P→0/N→1** for a returned list subsequently changed by `finally`; alias-through-return limitations at draft:242 are relevant. E:3751-3754 snapshots the return before finalization.
- `containers_repeat_shared_nested_pos.py` / `_neg.py`: **P→0/N→1** for mutation shared between two repeated references to the same nested list. Draft:242's container-alias limitation applies, although draft:142's unqualified ordinary-repetition description aggravates the expectation.

The supplied 11-item `astra-static-findings.json` remains a separate prior review. I did **not** rerun its numeric-index allocation panic or repetition-overflow hang, nor depend on `astra-static-repro/` author results. Those are **author repro pending** here, not independently measured crashes. Fresh probes confirm/extend findings 2, 3, 4, 7 and 8 as marked above. The invalid-arity test observation is already prior static finding 11, not new credit.

## Probe scores

Run all 108 with:

```sh
python3 pysa-bench/astra-probes/probe3.py "$V5" --out "$P/rerun-v5.json"
python3 pysa-bench/astra-probes/probe3.py "$V3" --out "$P/rerun-v3.json"
```

The actual retained executions ran the 88-case and 20-case manifests separately; their union is now the default. Main rejects `--taint-source` with exit 2, so assigning it a semantic zero would be misleading.

| Category | v5 | v3 | Main |
|---|---:|---:|---|
| Finally interactions | 14/18 | 7/18 | N/A |
| Async/deferred | 14/20 | 14/20 | N/A |
| Closures/defaults | **9/20** | **12/20** | N/A |
| Aliases | 6/12 | 4/12 | N/A |
| Exceptions | 6/8 | 4/8 | N/A |
| Generators | 8/12 | 8/12 | N/A |
| Class/global state | 6/8 | 4/8 | N/A |
| Containers/splats | 4/10 | 3/10 | N/A |
| **Total** | **67/108** | **56/108** | **No taint interface** |

v5 has **11 v3-pass→v5-fail cases**: `async_late_mutable_default_neg`, `async_kw_factory_pos`, `closure_mutate_after_handoff_neg`, `closure_default_alias_neg`, `closure_lambda_default_alias_neg`, `closure_nonlocal_alias_rebind_neg`, `exceptions_cause_not_message_neg`, `containers_dict_default_mutation_neg`, `async_task_callable_pos`, `closure_returned_default_pos`, `closure_setter_after_capture_neg`. Exact reports are retained, not just Boolean scores. This is adversarial feature coverage, not a representative precision/recall estimate.

## Performance and termination findings

Every fresh semantic run and bounded stress run completed: **no observed panic, hang, or timeout**. This does not clear the unexecuted prior-static numeric allocation/overflow findings. Fresh 108-case subprocess wall totals were **0.8313s v5 / 0.8467s v3**. Each semantic/performance invocation had a four-second timeout.

Fresh stress programs (`astra-probes/performance/`; `measure.py` retains generator and execution method):

| Family / sizes | v5 CLI wall seconds | Result |
|---|---|---|
| Nested `finally`, each level adding conditional return: 8/16/32 | .00769 / .00950 / .00952 | 1 finding each; no cap |
| Alias fan-out and divergent joins inside loops: 16/64/128 | .01004 / .01840 / .04002 | 1 finding each; no cap |
| Deferred await chain: 8/32/64 | .00901 / .00894 / .01021 | 1 finding each; no cap |
| Distinct closures passed through `apply`: 16/64/128 | .00922 / .01203 / .01722 | 16/64/128 findings; no cap |

The alias family grows materially faster than the other families over these sizes; startup and tiny samples preclude a complexity claim. **[INFERENCE]** repeated environment cloning and alias scans at E:1064-1069,3144-3157,4080-4088,4136-4149 are plausible contributors. No peak-RSS or repository-scale memory bound was measured.

Exact supplied pathology comparison (single run each, same command flags as semantic probes):

| Input | Draft v3/v5 | Reproduced v3/v5 |
|---|---|---|
| `alias_chain_10000.py` | .10/.24s | **.11670/.25667s** |
| `deep_finally_400.py` | .03/.04s | **.04718/.04421s** |
| `deep_finally_return_400.py` | .03/.03s | **.04819/.04141s** |
| `many_branches_500.py` | .02/.02s | **.03017/.02853s** |
| `alias_fanout_rebind_1000.py` | .01/.02s | **.02487/.02183s** |

All exited 0. Five-run corpus timing found **v5/v3 median ratio 0.992**, rather than the draft's 1.047. Different load/method details readily prevent exact wall-time reproduction; neither pair establishes a generally faster/slower engine. The draft's earlier 4.2s first-build alias-chain result is historical and was not independently reproduced.

## Draft and README honesty findings

1. **False completeness guarantee.** Draft:150: “Every round-2 silent cutoff is now counted, and an audit of the remaining `.take()` cutoffs found none left.” README:2323-2325: “Caps that drop or widen facts are counted in `stats.truncations`, and a dropping cap clears `stats.complete`.” A01 reaches an uncounted depth guard and loses a real flow. Searching only `.take()` cannot justify the broader guarantee. This is specifically about caps; the “not sound” disclaimer does not excuse it.
2. **Full await value overclaim.** Draft:130: “Awaiting returns the body's full return value: taint, types and callables.” Draft:132 says the unknown-callee projection covers `gather`/`create_task`. A05 demonstrates that combining those claims drops callable/type results. The direct-await regression case T:1100 exercises a different route.
3. **Snapshot is not a closure cell.** Draft:125 calls the feature “Closures and defaults”; status:13 explicitly claims “closure cells with definition-time defaults.” E:5619 uses an immutable copied environment, not shared evolving cells. A03/A04/A09 demonstrate the observable difference, even without reflection or unknown branch conditions.
4. **Typed exits do not complete return-value identity.** Draft:108 says pending exits are re-emitted with the post-finally environment, but A02's returned callable still carries its pre-finally capture. This is more than path mixing: each positive/negative program has a deterministic value.
5. **Ordinary repetition claim is simply too broad.** Draft:142: “`xs * n` with a literal `n` copies exact indices.” E:5431-5433 handles ordinary multiplication by operand-taint union. A06's zero repeat proves the mismatch. The new test named for repetition tests only augmented assignment.
6. **Not fair to call round-2 1–9 and 11 resolved.** Draft:281 says “v5 resolves them as follows”; rows 285–295 say “Fixed.” Narrow these to specific prior cases. New evidence directly challenges #1 (A02), #3 (A05), #4 (A07/A10), #5 (A01), #7 (A03/A04/A09), #8 when composed with #2 (A13), and #11 (A12). #9 has the prior-static conditional-shadow finding, not independently rerun here. The fresh tests do not establish a separate new #6 failure; its test still fails to pin convergence/accounting. Do not convert absence of a fresh counterexample into a universal fix claim.
7. **README caveats are narrower than the actual failures.** README:2326-2328 names path-insensitivity, callee exceptions, and unknown-call approximation. That does not tell users about stale mutable defaults, broken nonlocal rebinding, or loss of callable results through standard task creation. The draft's longer alias/global limitations are materially better and were credited above.
8. **Numerical claims mostly survive, but evidence scope matters.** Corpus output/old probes are reproducible and the fixture explanations are supported. Unreproduced 2,201/40 aggregate tests and exact timing samples need retained exact-tree execution provenance. The 44-modified-functions figure needs its precise attribution script. Current checks do not independently establish those numbers.
9. **Appropriately candid statements should remain.** Draft:13 already says “not ready to merge”; draft:235 admits tuning/overfitting and asks for fresh probes; draft:237 admits unmeasured precision; draft:243 admits cross-function state limitations; draft:250 admits unrun release gates. This review does not relabel those disclosures as deception.

## Test-suite gaps

All nine new tests use finding counts, directly or through `assert_findings` at T:976-980. **None of the nine asserts `complete`, `converged`, a truncation category, source/trace identity, or a concrete Python execution oracle.** A plausible regression can preserve their counts while violating their titles.

| New test | What it pins | Plausible missed regression / observed evidence |
|---|---|---|
| `break_and_continue_resume_after_the_finally_that_runs_on_them` T:984 | Scalar break/continue cleanup; return overriding break | Returned closure/list identity after finally, aliases/coroutines/context-manager exits; A02 and disclosed returned-list pair |
| `re_raised_and_chained_exceptions_keep_their_payload` T:1007 | Bare raise inside handler; direct explicit cause read | Bare raise in finally, context stack and message isolation; A08/A12 |
| `loops_run_until_their_state_stops_changing` T:1021 | One three-step propagation in `range(4)` | A fixed four-pass implementation could pass. No assertion of stability, exhausted 8/4/2 budget, nested loops or payload-sensitive convergence |
| `aliases_made_on_one_path_survive_the_join` T:1027 | One branch write; one loop alias; rebinding the alias name | Rebinding the *root* instead of its alias, sibling identity after delete/rebind; A07/A10 |
| `closures_passed_on_see_the_bindings_at_the_call_and_defaults_at_definition` T:1050 | Scalar captures and scalar defaults in same frame | Mutable defaults, shared callbacks after handoff, returned default substitution; A03/A04/A09 |
| `coroutine_bodies_run_only_when_awaited_or_iterated` T:1077 | Several important direct-await/no-await counts | Mutable deferred arguments; full values through task wrappers; async splats and finally-return captures; A05/A11/A13 |
| `arguments_after_an_unknown_splat_may_land_in_later_parameters` T:1120 | First positive calls `check(first, second)` with three positional arguments | Prior static finding 11: invalid Python call is rewarded. Fresh valid `*rest` async variant still fails (A13); second positive does not repair first case |
| `instance_and_subclass_attributes_shadow_class_attributes` T:1134 | Definite shadows and unconditional delete | Conditional presence/fallback; prior static finding 10, author repro pending |
| `repetition_copies_elements_and_ignores_the_count` T:1152 | Three `*=` scenarios | Plain `*`, zero/negative counts, shared repeated nested object identity; A06 and disclosed nested-reference pair |

The retained 53-test executable passing while 41 fresh programs fail is direct evidence of these coverage holes, not evidence that the suite was falsified. The 11 v3 regressions deserve paired negative controls rather than only new positive examples.

## Top 5 things to fix before merge

1. **Make every semantic cutoff observable**, starting with unknown-call callback inline depth (A01); test both the below-cap positive and above-cap incomplete case. Audit guards/early returns, not only `.take()`.
2. **Represent shared object/cell identity consistently** across alias detachment, nonlocal writes, higher-order handoff, defaults and deferred arguments (A03/A04/A07/A10/A11). Immutable value snapshots plus caller variable names are insufficient.
3. **Preserve and substitute the entire deferred/callable value**, including types, callables, defaults, keywords, mapping arguments and splat position across summaries and unknown-await wrappers (A05/A09/A13).
4. **Compose finalization with returned cells and active exceptions**, not just a copied environment and separately aggregated return value (A02/A12); distinguish exception payload from cause/context when stringifying (A08).
5. **Cover real Python operations and publish scoped evidence**: ordinary `*`, generator execution/`yield from`, valid-arity splat tests and clean-mutation negatives; replace unconditional “Fixed”/cap guarantees, retain exact-tree CI provenance, and rerun held-out probes rather than presenting tuned old scores as generalization.

Workflow availability: `awa status --repo NeuralNotwerk/cgg --json` reported `managed:false`; no issue/project changes were made. Vox reported that the operator declined a room for this repository. LSP was unavailable (`rust-analyzer` absent in the configured nightly toolchain); source inspection and the retained cgg mechanism graph were used instead.
