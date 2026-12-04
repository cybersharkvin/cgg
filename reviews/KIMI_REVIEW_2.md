# Adversarial review, round 2: v4 Python taint analysis

## Verdict and reproduction

**Do not merge v4 as written.** The original 161 probes now pass, the four original cap probes expose their truncation metadata, malformed ports fail closed, and the corpus/default-output claims reproduce. Those are substantial fixes. The new machinery nevertheless has 40 mismatches on 103 new probes, including both false negatives and false positives. Every one of those 40 mismatches reported `stats.complete: true`.

Unless stated otherwise, I ran the supplied v4 binary as `BIN FILE --lang python --jobs 1 --taint-source '(^|\.)source$@return' --taint-sink 'sink$@#0' --taint-format json --no-graph -q`. New sources, full JSON reports, runners and logs are under `/tmp/kimi-review2/`; retained result directories were not modified. `P` below means at least one finding, `N` means zero. The binaries were v4 `d67c2a8e…bc7`, v3 `9440d87a…efa`, and main `4782b3cc…bfc`. The v4 patch hash matches the draft, `c9a45e35…d692`; a clean-base `git apply --check` passed.

## 1. Round-1 findings

| Round-1 finding | Fixed? | Evidence |
|---|---|---|
| Statements after `return`/`raise`/`break`/`continue` execute | **Yes for the reported cases** | `python3 .scratch/pysa-bench/kimi-probes/probe.py V4` printed **161/161**. New all-branches-return, try/else-return, return-in-with and while-true/else probes also returned 0. Abrupt exits through `finally` are a new, separate defect below. |
| Returning `finally` does not replace a pending return | **Yes for return/raise replacement** | Original probes pass; nested inner-source/outer-clean returned 0 and outer-source returned 1 (`engine.rs:3978-3995`). A `return` overriding `break` is still wrong. |
| `except E as e` loses a directly raised value | **Yes for direct raises** | Original `str(e)` probe passes; new explicit-payload-with-cause and raise-in-finally probes returned 1. Bare re-raise and `__cause__` still return 0. |
| Mutable aliases do not share updates | **Partially** | Original list/dict/object cases, three-name chains, `del`, ordinary callee mutation and two nonlocal write cases pass. Diverging branch and loop-created aliases both produced `P→0`; nonlocal rebinding produced `N→1` (`engine.rs:2980-2994`, `6330-6335`). |
| Splat/container overwrite and `xs *= 2` semantics | **Partially** | Original dict/list overwrite and flat repetition probes pass, as do offset splats and repeated literal-key replacement. Empty-splat overwrite, repeated-index cleaning, nested repetition and tainted multipliers fail (`engine.rs:3653-3683`, `4571-4605`). |
| Closures snapshot values at definition | **Partially** | Direct lambda/def late binding, returned snapshots and simple loop closures pass. Passing the same closure through `apply` gives `P→0` and `N→1`; lambda/def defaults are evaluated at call time, with lambda defaults regressed from v3 (`engine.rs:6061-6084`, `6245-6266`). |
| `*args`/`**kwargs` lose sink flows | **Partially** | Original three cases, method splats, kwargs merging, two-splat/two-dsplat and kwargs-return probes pass. `check(*args, '')` loses a source destined for `second` (`P→0`) because unknown splat length is discarded during parameter binding (`engine.rs:7253-7270`). |
| Un-awaited coroutine results and `async with __aenter__` | **Partially** | Original external-result and `__aenter__` probes pass. Un-awaited body sinks/mutations still produce findings; known await helpers, awaited gather/create_task, awaited callable results and async-generator negatives fail (`engine.rs:786-818`, `6083-6095`). |
| Class attributes are invisible through instances/subclasses | **Partially** | Original reads, inherited reads and deleted-instance-attribute fallback pass. Definite instance/subclass shadowing now causes two `N→1` regressions (`engine.rs:4423-4459`). |
| f-string format-spec expressions are dropped | **Yes** | Original probe passes; no new format-spec mismatch was found. |
| Comprehension walrus does not escape | **Partially** | Original, nested, filter, dict-value and closure interactions pass. Walrus rebinding of an alias writes through the old target (`N→1`) because the weak leak uses canonicalized `bind_key` (`engine.rs:3186-3200`, `4714-4730`). |
| Caps silently discard/widen while `converged: true` | **Partially** | The original label/callable/field/index cases now emit the promised metadata (details below), but four-pass loop propagation, nested-function inline depth and NamedTuple index 16 lose flows with `complete: true`, no relevant truncation. |
| Malformed `@#...` ports become regex text | **Yes** | Sink `@#no`, `@#-1`, `@#`, source `@*`, sanitizer `@#no`, and malformed TITO all exited 1 with explicit diagnostics; a valid regex containing `@(...)` exited 0. |
| Benchmark labels overstate matching/detection | **Yes** | The draft now says fixture detection is any finding, matching uses any trace site, raw findings are per-rule, and the negative fixtures are not an FP measure. An independent v4 rerun matched every summary field. |
| Before/after adapter and timing aggregates are mislabeled | **Yes, editorially** | The draft explicitly says the adapter changed between v2/v3, labels cgg 0.19 s an amortized mean, and scopes Pysa timings to v3/indicative-only. |
| Contradictory README no-taint text | **Yes, but a new cap claim is false** | All three passages now distinguish call reachability from opt-in taint (`README.md:1955-2004`, `2314-2327`). The new statement that every lossy cap clears `complete` is disproved below. |
| Mandatory changelog/performance work mischaracterized | **Partially / honestly outstanding** | The draft now quotes the push contract correctly and admits both are absent. They remain release gates, not completed work. |
| Taint CLI reuses `DeadCodeFormatArg` | **No** | `cli.rs:390-391` still couples the two grammars. Non-blocking today. |
| Engine concentration/reviewability | **Regressed in size** | `engine.rs` grew from 6,648 to 7,349 lines; v3→v4 is +838/−137. The v4 self-analysis reports 207 functions in that module. New parallel control-exit channels are implicated in the `finally` bugs. |

The two probe corrections are legitimate. `closure_late_binding_pos.py` and `closure_late_clean_neg.py` are identical programs and both pass `""`, so `N` is correct. On `async_unawaited_source_neg.py`, the unanchored `source$@return` produced 1 finding while `(^|\.)source$@return` produced 0 because the former also matches `asource`.

## 2. New probes

I used **103 new semantic programs**, not variations of the author's Rust fixtures. There were **63/103 fully expected outcomes and 40 mismatches**. Two further mismatches (`global_rhs_alias_mutation_pos` and `global_alias_mutation_pos`) exercise the draft's stated “taint does not cross functions through globals” caveat; I do not count those as new blockers. The other failures contradict either Python flow semantics or an explicit v4 claim. All observed counts below are `len(findings)`; **all 40 mismatching rows had `complete: true`**.

### Control flow and exceptions (20)

| Probe | Expected → observed |
|---|---:|
| `if_all_branches_return_neg` | N→0 |
| `try_else_skipped_by_return_neg` | N→0 |
| `finally_raise_overrides_return_neg` | N→0 |
| `nested_finally_inner_source_outer_clean_neg` | N→0 |
| `nested_finally_outer_source_pos` | P→1 |
| `finally_break_assignment_pos` | **P→0** |
| `finally_break_clean_override_neg` | **N→1** |
| `finally_continue_assignment_pos` | **P→0** |
| `finally_continue_clean_override_neg` | **N→1** |
| `finally_return_overrides_break_neg` | **N→1** |
| `return_inside_with_neg` / `_pos` | N→0 / P→1 |
| `while_true_break_skips_else_neg` | N→0 |
| `re_raise_preserves_exception_pos` | **P→0** |
| `exception_explicit_cause_pos` | **P→0** |
| `exception_new_payload_with_cause_pos` | P→1 |
| `raise_from_finally_to_outer_handler_pos` | P→1 |
| `loop_needs_three_passes_pos` | P→1 |
| `loop_needs_four_passes_pos` | **P→0** |
| `finally_alias_write_pos` | P→1 |

### Aliases, `del`, `global` and `nonlocal` (19)

| Probe | Expected → observed |
|---|---:|
| `three_names_write_pos` | P→1 |
| `three_names_middle_rebind_neg` | N→0 |
| `three_names_root_rebind_pos` | P→1 |
| `diverging_branch_write_pos` | **P→0** |
| `loop_created_alias_write_pos` | **P→0** |
| `same_alias_both_branches_pos` | P→1 |
| `delete_original_keeps_alias_pos` | P→1 |
| `delete_alias_then_rebind_neg` | N→0 |
| `delete_original_then_mutate_alias_pos` | P→1 |
| `callee_rebinds_parameter_neg` | N→0 |
| `callee_rebind_preserves_original_pos` | P→1 |
| `callee_mutates_without_rebind_pos` | P→1 |
| `nonlocal_rhs_alias_pos` / `nonlocal_alias_write_pos` | P→1 / P→1 |
| `finally_break_alias_write_pos` | **P→0** |
| `global_rhs_alias_mutation_pos` | **P→0** (documented global limitation) |
| `global_alias_mutation_pos` | **P→0** (documented global limitation) |
| `global_alias_rebind_neg` | N→0 |
| `nonlocal_alias_rebind_neg` | **N→1** (v3 returned 0) |

### Closures (11)

| Probe | Expected → observed |
|---|---:|
| `def_late_binding_pos` / `def_late_clean_neg` | P→1 / N→0 |
| `loop_closure_after_pos` | P→1 |
| `loop_closure_clean_after_break_neg` | N→0 |
| `higher_order_same_frame_pos` | **P→0** |
| `higher_order_same_frame_clean_neg` | **N→1** |
| `returned_snapshot_pos` / `returned_snapshot_clean_neg` | P→1 / N→0 |
| `lambda_default_definition_time_pos` | **P→0** (v3 returned 1) |
| `def_default_definition_time_pos` | **P→0** |
| `loop_higher_order_closure_pos` | P→1 |

### Coroutines and async generators (18)

| Probe | Expected → observed |
|---|---:|
| `awaited_direct_pos` | P→1 |
| `unawaited_internal_sink_neg` | **N→1** |
| `awaited_internal_sink_pos` | P→1 |
| `unawaited_mutation_neg` | **N→1** |
| `known_helper_awaits_pos` | **P→0** (v3 returned 1) |
| `known_helper_ignores_neg` | N→0 |
| `known_helper_returns_coroutine_neg` | N→0 |
| `known_helper_double_await_pos` | P→1 |
| `awaited_callable_result_pos` | **P→0** (v3 returned 1) |
| `awaited_typed_result_pos` | **P→0** |
| `async_generator_unconsumed_neg` | **N→1** |
| `async_generator_iteration_pos` | P→1 |
| `unknown_gather_awaited_pos` | **P→0** (v3 returned 1) |
| `unknown_gather_unawaited_neg` | N→0 |
| `unknown_create_task_awaited_pos` | **P→0** (v3 returned 1) |
| `unknown_function_awaited_pos` | **P→0** (v3 returned 1) |
| `async_with_exit_sink_pos` | P→1 (direct in-body summary; not an exit-dispatch test) |
| `async_with_exit_mutation_pos` | **P→0** (shows `__aexit__` mutation is not applied) |

### Splat and kwargs ports (10)

| Probe | Expected → observed |
|---|---:|
| `splat_into_method_pos` | P→1 |
| `unknown_splat_before_trailing_pos` | **P→0** |
| `known_splat_before_trailing_neg` | N→0 |
| `kwargs_forward_to_named_pos` | P→1 |
| `kwargs_merge_with_explicit_pos` | P→1 |
| `kwargs_into_method_pos` | P→1 |
| `two_splats_second_tainted_pos` | P→1 |
| `two_dsplats_second_tainted_pos` | P→1 |
| `splat_self_receiver_clean_neg` | N→0 |
| `kwargs_return_then_read_pos` | P→1 |

### Class attributes (6)

| Probe | Expected → observed |
|---|---:|
| `instance_attribute_shadows_tainted_class_neg` | **N→1** (v3 returned 0) |
| `subclass_attribute_shadows_base_neg` | **N→1** (v3 returned 0) |
| `subclass_reads_tainted_base_pos` | P→1 |
| `instance_attribute_shadows_clean_class_pos` | P→1 |
| `delete_instance_reveals_class_pos` | P→1 |
| `instance_write_does_not_write_class_neg` | N→0 |

### Containers (9)

| Probe | Expected → observed |
|---|---:|
| `repeat_multiplier_not_element_neg` | **N→1** |
| `repeat_then_overwrite_every_index_neg` | **N→1** (v3 returned 0) |
| `empty_splat_then_overwrite_neg` | **N→1** (v3 returned 0) |
| `empty_splat_then_source_pos` | P→1 |
| `offset_splat_copy_pos` | P→1 |
| `offset_splat_overwrite_neg` | N→0 |
| `repeat_nested_element_pos` | **P→0** |
| `dict_repeated_literal_override_neg` | N→0 |
| `dict_override_clears_nested_neg` | N→0 |

### Comprehension walrus (6)

| Probe | Expected → observed |
|---|---:|
| `nested_comprehension_walrus_pos` | P→1 |
| `comprehension_filter_walrus_pos` | P→1 |
| `walrus_rebinds_alias_neg` | **N→1** (v3 returned 0) |
| `walrus_then_closure_pos` | P→1 |
| `walrus_enclosing_function_scope_pos` | P→1 (exactly one of the source/clean sinks) |
| `dict_comprehension_value_walrus_pos` | P→1 |

### Cap-specific probes

The first four rows reproduce the original cap attacks and credit the fix. The remaining rows attack unaccounted paths.

| Program | Correct result | Observed |
|---|---|---|
| 100 rule labels | 100 findings; incomplete | **96**, `complete:false`, `labels/lossy/events=4`, leading `INCOMPLETE` |
| 10 callable alternatives, source in last | At least 1; incomplete | **0**, `complete:false`, `callables/lossy/events=2` |
| 60 dict fields, clean `k0` and tainted `k59` | Ideally only `k59`; any widening must be disclosed | **2** (the clean-key FP remains), `complete:true`, `fields/lossy=false/events=12`, leading `IMPRECISE` |
| 20 list positions, clean 0 and tainted 19 | Ideally only index 19; any widening must be disclosed | **2** (the clean-index FP remains), `complete:true`, `indexed_positions/lossy=false/events=4` |
| Thread target argument 16 of 17 is the only source | P; incomplete if dropped | **0**, `complete:true`; only an `indexed_positions` **widening** event from the literal |
| NamedTuple field/index 16 of 17 is the only source | P; incomplete if index alias is omitted | **0**, `complete:true`, **no truncation** (`engine.rs:6649-6656`) |
| Five annotation classes, with an independent direct flow | Direct flow plus a `types` cap event | **1**, no truncation; `.take(MAX_TYPES)` is silent (`engine.rs:2745-2752`) |
| Five callable arguments to an unknown call, plus a direct flow | Direct flow plus a callback-cap event | **1**, no truncation; `.take(4)` is silent (`engine.rs:6670-6682`) |
| Four nested functions, source in the outer free variable | P; inline-depth event if folded to summary | **0**, `complete:true`, no truncation (`engine.rs:6060-6085`) |

### Termination and pathological inputs (26 programs)

No crash, timeout or wrong finding occurred in these runs. Times are wall time for the whole CLI, not a steady-state engine benchmark.

| Family | Sizes | Expected → observed | Wall time by increasing size |
|---|---|---|---|
| Nested `if` | 50, 100, 200, 400 | P→1 each | .0085, .0085, .0103, .0181 s |
| Alias chain | 100, 500, 1,000, 2,000 | P→1 each | .0085, .0129, .0192, .0343 s |
| Longer alias chain | 5,000, 10,000 | P→1 each | .0918, .2401 s |
| Alias fan-out then root rebind | 100, 500, 1,000 | P→1 each | .0086, .0134, .0201 s |
| Wide environment, three joins | 50, 200, 500 variables | P→1 each | .0082, .0097, .0133 s |
| Many sequential branches | 50, 200, 500 | P→1 each | .0127, .0160, .0273 s |
| Nested `finally`, normal return path | 50, 100, 200, 400 | P→1 each | .0093, .0113, .0172, .0397 s |
| Nested `finally`, inner source return | 50, 200, 400 | P→1 each | .0120, .0168, .0398 s |

The 10,000-name chain's 0.24 s is acceptable for this stress input, but the implementation still performs quadratic-looking alias scans/clones as discussed below; these small programs are not a repository-scale memory measurement.

## 3. Verdicts on the updated PR's claims

| Claim | Verdict | Evidence | Correction |
|---|---|---|---|
| Base `d66e380`, patch hash, clean apply, 17 files +9,966/−10 | **Holds** | HEAD/hash/`--numstat` match; reproduced patch is byte-identical (380,571 bytes); clean-base apply exited 0 | None. |
| Line breakdown: 8,692 module, 974 tests, 300 other | **Holds** | `wc -l`: 7,349 + 1,343 + 974; arithmetic matches | None. |
| Taint off: no reparse/fixed point; only two checks and one pipeline branch | **Holds for the narrow `analyze_in_pool` claim** | `lib.rs:223-232`, `2057-2072`; default A/B below | Do not generalize this to a measured zero-cost claim; the draft already labels that inference. |
| Six flags, Rust/Python report APIs, replay and validation errors | **Holds statically and on exercised CLI paths** | helped/source inspection; replay and half-specified runs exited 1; malformed source/sink/sanitizer/TITO ports exited 1 | Python-extension runtime behavior remains covered only by the author's unretained pytest claim. |
| Default Mermaid and dead-code JSON are byte-identical | **Holds** | On Pysa fixtures, Mermaid SHA `0170fb9b…8e`, dead JSON `1b00ba6a…8f` matched main/v4 (5,158 lines). On `crates/`, Mermaid `2ff45f87…65` and dead JSON `6c7c25a5…65` matched (21,319 lines) | None. |
| Self-analysis excerpt with engine→taint `42x`, taint→engine `4x` | **False for v4** | The exact command in the worktree prints **48x** and **8x** (`/tmp/kimi-review2/self-change-exact.mmd`); module has 207 engine functions | Regenerate the excerpt rather than preserving intermediate counts. |
| Only `analyze_in_pool` calls `taint::analyze` | **Holds** | Exact `-n 1` self-analysis has only `N0["cgg::analyze_in_pool"] → N5["cgg::taint::analyze"]` | None. |
| Rule ids, ordered transforms, sanitizer roles, partners, literal/global selectors, ports and TITO | **Holds on the exercised rule surface** | Original 161 probes and focused malformed-rule runs pass; the v3→v4 semantics here are unchanged except port validation | Keep regression coverage while changing value/control domains. |
| Dynamic taint edges remain local; graph object/default output is unchanged | **Holds** | `augment_dynamic_edges` remains a side index and both full default A/B comparisons matched | None. |
| Placement, slicing, shared summaries, dependent worklist, `12 * units + 16` | **Holds as implementation description** | Unchanged core paths plus `engine.rs:1826`; original probes pass | This does not make intra-function loop propagation converged; see two-pass defect. |
| Basic control termination and pending-return replacement | **Overstated** | Basic cases pass, but five break/continue-finally outcomes and return-over-break fail | Restrict claims until abrupt outcomes retain their kind and post-finally environment. |
| Must-aliases split safely at diverging joins and rebinding | **False as a completeness claim** | Diverging branch and loop-created alias both `P→0`; nonlocal/walrus rebind `N→1` | Describe this as limited must-alias tracking with unsound joins until fixed. |
| Closures read free variables when run; returned closures snapshot at return | **Overstated** | Direct cases pass; higher-order calls return stale/empty values; definition-time defaults fail | Add callable-cell/default semantics or list these limitations prominently. |
| Packs reach the sink ports they unpack into | **Overstated** | Basic packs pass; unknown splat followed by a concrete argument gives `P→0` | Preserve positional uncertainty through port routing and parameter binding. |
| Coroutine bodies have effects/results only on `await` | **False** | Un-awaited internal sink and mutation each `N→1`; invocation happens before `awaitable(result)` at `engine.rs:6083-6095` | Defer hits/mutations as well as the return value. |
| Await preserves the produced value and known helpers can await arguments | **False** | Awaited callable/type results and `awaiter(fetch())` all `P→0`; callable result regressed from v3 | Store a full pending value and model await as a parameter projection in summaries. |
| Unknown callees include argument pending-await taint in their result | **False on ordinary unknown-call routing** | `await unknown(fetch())`, `await asyncio.gather(fetch())`, and `await create_task(fetch())` all `P→0`; `unknown_call` uses `args.all_taint()` at `engine.rs:6672`, which excludes `AWAIT` | Route pending taint into an awaitable result without tainting the un-awaited wrapper. |
| Async generators are excluded correctly by “coroutine = async def with no yield” | **Overstated** | Exclusion avoids the coroutine wrapper but eagerly taints `sink(values())`: `N→1` | Add an async-generator/iteration value state; do not eagerly treat one as its yielded value. |
| `async with` awaits `__aenter__` | **Holds narrowly** | Original probe and direct async-with result pass | No `__aexit__` write-back occurs; disclose or implement it. |
| Dict/list overwrite, repetition and f-string fixes | **Overstated for containers; f-string holds** | Four new container combinations fail while original cases pass | Add known-length/overlap semantics and regression-test nested/overwritten repetition. |
| Walrus binds in enclosing scope | **Holds for plain names, not aliases** | Five variants pass; alias rebind gives `N→1` | Weak zero-iteration joins must fork/rebind the name, not write through its old target. |
| Every bounded abstraction counts every give-up; all lossy ones clear `complete` | **False** | Four-pass loop, nested-function inlining, NamedTuple index 16 all lose findings with `complete:true`; annotation `.take(4)` and callback `.take(4)` are also silent | Centralize cap accounting and include loop/function-inline/index-drop cases before making this guarantee. |
| Workspace 2,192 tests; targeted 44 tests; clippy | **Unverifiable execution claims** | There are 44 `#[test]` functions in `tests/taint.rs`; no retained logs. I did not build or run the suites | Attach exact-tree CI logs. The 44 tests miss every new mismatch above. |
| `selector_ports_are_unambiguous` behavior | **Holds behaviorally on CLI** | All malformed forms tested exited 1; test source covers the same cases | The Rust test's pass status itself remains unrun here. |
| `docs-check.py`, rustfmt clean | **Holds** | Both exited 0 on the v4 worktree/touched Rust files | `docs-check` does not validate taint semantics or the stale PR excerpt. |
| markdownlint, maturin/pytest 40 | **Unverifiable here** | `markdownlint-cli2` is unavailable; extension was not built | Supply CI logs/artifacts. |
| Reviewer's 161/161 probes | **Holds** | Observed `161/161 probes as expected` | Two corrected expectations are justified above; this suite has no coverage for the new combinations. |
| Corpus: 140 fixtures, 796 issues, 106/34 positive/negative, 132 runs, 18 unsupported rule runs | **Holds** | Independent rerun under `/tmp/kimi-review2/corpus-v4` produced an identical `summary.json` and semantically identical 132 reports/rules files | Keep the existing output-derived/unsupported caveats. |
| 102/106 detected, 727 callable, 716 line (89.9%), 750 pairs, 5,790 raw, 899 unique, 3 negative | **Holds numerically** | Fresh summary and independently recomputed 899 `(fixture,callable,path,line)` records | These remain fit/recall metrics, not precision/generalization. |
| Every v3→v4 fixture change is the listed four | **Holds** | TSV comparison found exactly `deadcode`, `dictionary`, `raise`, `overmatching`; all stated columns match | None. |
| `deadcode` drop agrees with fixture intent; dictionary loses two un-awaited coroutine issues | **Holds** | `deadcode.py:45,52` marks both Pysa FPs; `dictionary.py:330,335` passes un-awaited coroutines | This does not validate eager sinks/mutations in other coroutine bodies. |
| v3/v4 native cost is the same; medians 1.40/1.36 s | **Parity holds; exact samples unverifiable/not reproduced** | My five-run medians were **1.697/1.733 s**, ranges 1.606–1.717 and 1.623–1.881, load average 5.23 | Publish commands/raw timings; exact old medians have no retained per-v4 artifact in the materials. |
| Historical v3 Pysa comparison is indicative, not a v4 speed claim | **Holds as scoped** | Draft explicitly says not remeasured and retains the prior caveats | No new v4 performance inference should be drawn. |
| Overfitting, output-derived rules, unmeasured precision, no held-out corpus, Python-only | **Holds / appropriately disclosed** | Explicit limitations match the supplied evidence | Add the newly demonstrated non-optional semantic limits, not just abstract “not sound” bullets. |
| Release gates/changelog/README regeneration/Node/schema additions are honestly described | **Holds as status disclosures** | Text matches push contract and source | Changelog/perf remain mandatory before push. |

## 4. Code quality of the new code

### Complexity and correctness invariants

The largest maintainability problem is not just the 7,349-line file. `Frame` now coordinates `live`, `breaks`, `continues`, `raises`, `try_depth`, `exits`, and `finally_depth` (`engine.rs:2646-2666`). A `break` is registered before its `finally`, returns are aggregated separately, and loop liveness is reconstructed later. The five failing loop/finally probes are direct consequences. Replace these interacting channels with typed per-path outcomes (`Normal`, `Return(value)`, `Raise(value)`, `Break`, `Continue`, each carrying its environment) and a single composition operation for `finally`. This is both the correctness fix and the useful refactor; merely splitting functions across files will not fix the invariant.

The value representation also repeats structural problems. `Value.fields` stores only `Taint`, so `awaitable` cannot retain result types/callables. Unknown splat shape is recorded in `CallArgs` but discarded at `bind_args`. Alias identity is encoded as a fake `Slot.types` string under `\u{1}alias:`. Dedicated recursive pending values, argument-shape records, and may-alias maps would be easier to verify than more special cases on these encodings.

### `Env` clones and hot-path cost

The concern is real in the code even though the small stress programs were fast:

- Every branch clones `base` for each arm and clones again in joins (`3780-3793`); diverging aliases clone both complete environments (`2980-2993`).
- Each recorded `raise`, `break`, `continue`, and abrupt `leave` clones the full environment (`3557-3569`, `3760-3767`). Handlers clone `handler_base` per arm (`3967`), and finally clones each exit again in `self.exits[exits..].iter().cloned()` (`3984`).
- `exits` is read by slice but never drained, so nested/sequential abrupt exits retain environments until the frame ends and outer `finally` blocks reprocess inner entries.
- `exec_loop` clones the head/base on every pass (`3816-3837`), `exec_try` clones its base and handler joins (`3920-3974`), and each inlined live closure clones the parent environment (`6260-6263`). `lambda_value` still snapshots the entire environment at definition as a fallback (`4550-4566`).
- `detach_root` scans every alias record on every strong root binding, while `materialize_alias` allocates vectors of strings/slot clones (`920-949`). This is structurally superlinear in alias/name count even though a 10,000-chain probe completed in 0.240 s.

Drain consumed exits, capture only free-variable cells, use persistent/shared environments or change lists, and maintain reverse alias adjacency instead of scanning every alias. Add peak-RSS and large-repository benchmarks before accepting the current clone-heavy design. The five-run corpus measurements did not show a material v3/v4 regression, but they are 140 tiny fixtures and cannot establish these bounds.

### Thread-local cap counters and schema

`CAP_EVENTS` is a `Cell<[u64;12]>` (`engine.rs:85-100`), reset at `taint::analyze` entry and drained after `engine::run` (`taint.rs:337-339`, `433-439`). Sequential same-thread runs reset correctly, different threads have independent counters, and there is no current plugin/callback path that re-enters analysis. I found no current cross-thread or reset defect. A future nested same-thread analysis would erase/misattribute outer counts **[INFERENCE]**, so the single-run ownership invariant should remain explicit or be replaced with an engine-owned counter passed through the run.

The JSON add-ons are ordered by the fixed `CAPS` table and backward-compatible as additions to a new, not-yet-released v1 report. The more important schema error is semantic: `lossy` is fixed per cap, but indexed positions are widening in a list literal and **lossy** when a Thread/NamedTuple index is omitted. Aggregate by `(cap, lossy)` or make each event carry its consequence. Define compatibility rules for cap names/consequences before freezing v1. `MAX_TRACE_STEPS` also still truncates rendered traces without an entry; at minimum distinguish report-witness truncation from flow-completeness caps.

### Panics and robustness

No production `.unwrap()`, `.expect()`, `panic!`, `unreachable!`, or `unsafe` was found in `taint/engine.rs`; the `.unwrap()` hits in `taint.rs` are unit tests. Other uses are `unwrap_or*` defaults. Deep nesting (400 `if` and 400 `finally`), abrupt nested returns, 500 branches, and the 10,000-alias chain terminated without a crash or timeout. This is good evidence, not a proof against larger parser/evaluator recursion.

### Other quality/release points

`TaintTruncation`, `complete`, and `converged` are useful API additions, and text reports lead with the corresponding `INCOMPLETE`/`IMPRECISE` limitation. The original cap behavior is therefore materially improved. Keep it, but do not advertise it as exhaustive yet. The `DeadCodeFormatArg` coupling remains a small pre-v1 API cleanup. The self-analysis excerpt and exact timing numbers should be regenerated with provenance rather than manually retained.

## 5. Ranked issues and concrete fixes

### Blocking

| Rank | Priority | Issue | Concrete fix |
|---:|---|---|---|
| 1 | P1 | **`finally` uses pre-finally break/continue states and stale break liveness.** Source assignments vanish (`P→0`), clean overrides retain taint (`N→1`), and return-over-break executes unreachable code. `break`/`continue` are saved at `3562-3569`, finally runs at `3983-3995`, then `finish_loop` blindly revives broken paths at `3853-3859`. | Register loop exits only after running `finally`; compose typed outcomes so a normal finally reinstates the pending exit with the final environment, while any abrupt finally outcome replaces all pending exits. Add all five probes as tests. |
| 2 | P1 | **Coroutine creation executes body effects.** Un-awaited `async def fetch(x): sink(x)` and parameter mutation both create findings because `invoke` computes hits/mutations/result before wrapping it (`6083-6095`). Async-generator objects likewise expose yielded taint immediately. | Represent deferred calls with callee+arguments or pending summary effects. Apply sinks, mutations and return substitution only at `await`; give async generators a separate deferred-iteration state. Test both positive awaited and negative un-awaited variants. |
| 3 | P1 | **Await loses full values and is not a summary operation.** `awaitable`/`awaited` retain only taint (`786-818`), dropping callable/types. Awaiting a parameter in `awaiter` does not project the caller's coroutine. Ordinary unknown calls discard pending taint (`6672`). | Store a full pending `Value` (including type/callable/fields), add an await access-path transform for parameter labels, and unwrap it in `await`. Partition unknown-call direct taint from pending taint so awaited gather/create_task works without dirtying the wrapper. |
| 4 | P1 | **Diverging alias joins and root write-back are unsound.** Materializing only the diverging name drops the possible `b→a` relation (`2980-2994`), causing branch/loop `P→0`. Nonlocal root write-back is weak and canonicalizes through the old alias (`6330-6335`), causing `N→1`; walrus has the same rebinding problem. | Track must-/may-alias edges at joins and weakly update every possible target. Strong root rebinding (including nonlocal/global write-back and executed walrus paths) must detach the name while preserving the old object for other aliases. |
| 5 | P1 | **Reports still claim `complete:true` after demonstrated losses.** A four-step loop chain, nested function inline-depth fallback, and NamedTuple index 16 each return `P→0` with no relevant truncation. | Audit every `.take`, `.truncate`, depth guard and positional cutoff. Record function-inline fallback at `6060-6085`, NamedTuple/Thread omitted indices at `6649-6656`/`7048`, annotation types at `2750`, and callbacks at `6670-6682`. Make consequence per event, not fixed per cap. |
| 6 | P1 | **Loop execution caps at two passes (one when nested) without convergence accounting.** `loop_needs_four_passes_pos` returns 0 at `engine.rs:3819-3821`. | Iterate until environment stability or record a lossy `loop_iterations` truncation and `complete:false`. Detect stability instead of unconditionally charging every loop. Add a chain longer than two shifts and a nested-loop case. |
| 7 | P1 | **Higher-order closures use definition snapshots/empty environments; defaults are call-time.** `apply(g)` yields both FN and FP; lambda defaults regressed from v3. | Capture shared free-variable cells that survive forwarding through callees, rather than relying on syntactic `nested_here`. Evaluate and store defaults on the callable at definition, for both lambdas and defs (`2833-2848`, `4550-4566`, `6260-6310`). |
| 8 | P1 | **Unknown splat length misbinds trailing concrete arguments.** `check(*args, '')` binds `second` only to `''`, losing a source when two arguments arrive (`7253-7270`). Port selection similarly falls back only if the explicit position list is empty (`5725-5740`). | Preserve splat segments into `bind_args`; bind affected parameters as a join of pack elements and trailing explicit values where their possible positions overlap. Include both routes in sink-port selection. |
| 9 | P1 | **Class-attribute fallback ignores shadowing.** MRO values are unioned even after definite instance/child attributes (`4423-4459`), producing two v4-only FPs. | Select the nearest definite attribute in instance→class→MRO order. Track definite versus possible presence across joins: a possible instance attribute joins the class fallback, while a definite clean one suppresses it. |
| 10 | P1 | **New repetition/splat indexing creates stale FPs and nested FNs.** `*=` joins the multiplier into element taint (`3672-3681`), repeated wildcard writes cannot be strongly cleaned, a known-empty splat is treated as unknown length (`4585-4603`), and nested `[*]` fields are not seen by concrete reads. | Do not join multiplier taint into elements; retain known literal repetition counts/lengths and exact per-index overrides; track known empty sequences; normalize wildcard indexed segments on concrete projection. Add all four counterexamples. |
| 11 | P2, blocking for basic exception coverage | **Bare re-raise loses the active exception and explicit causes are discarded.** Both probes return 0 (`3548-3557`). | Maintain an active-exception stack for bare `raise`; store `__cause__`/`__context__` as fields while keeping cause taint out of the new exception's ordinary string value. Test both payload and cause paths. |

### Non-blocking, but required before the claims are published

| Priority | Issue | Concrete fix |
|---|---|---|
| P2 | `__aexit__` is never dispatched; its attribute mutation after `async with` is missed (`4024-4082`). | Invoke/await `__aexit__` on normal and exceptional outcomes and write back receiver mutations; otherwise add this explicitly to limitations alongside the existing exception caveats. |
| P2 | PR's self-analysis numbers and native timing samples do not reproduce verbatim. | Regenerate 42x/4x to 48x/8x, retain raw timing JSON and command/load metadata, and describe exact old medians as historical. |
| P2 | The 44-test suite provides false confidence despite 40 new mismatches. | Promote one minimal source fixture per failure plus expected `complete`/truncation fields. Include v3→v4 regressions specifically, not only the happy path for each new feature. |
| P3 | Environment ownership and engine size will obstruct further semantic fixes. | First introduce typed outcomes/full pending values/may-alias cells, then split rule/domain/summary/control/call code. Add large-repo peak RSS/latency rather than optimizing from tiny-fixture timings. |
| P3 | CLI format grammar is coupled to dead code. | Introduce a dedicated `TaintFormatArg` before publishing the CLI contract; retain current text/json behavior. |
| P3 | Trace truncation is outside the new accounting model. | Add witness-step truncation metadata or explicitly state that `complete` concerns finding flows, not complete witnesses. |

## Bottom line

v4 fixes the exact round-one examples and substantially improves reporting and documentation accuracy. It is not yet a reliable implementation of the newly advertised semantics. The next revision should prioritize outcome/cell/value representations that make the new features compositional, then enforce completeness at every cutoff. Retuning against the same Pysa fixtures will not address the 40 independently observed mismatches here.
