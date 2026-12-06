# What changed for the model using cgg?

**On eight blinded code questions, correct answers went from 3/8 to 7/8 (+50 percentage points), total provider tokens fell 8.8%, and tokens per correct answer fell 60.9%.** This compares two graph producers on a small panel, not each of seven PRs in isolation.

| Across the same eight questions | Released 0.16.0 | Combined graph candidate |
|---|---:|---:|
| Correct | 3 | 7 |
| Wrong / unknown | 2 / 3 | 1 / 0 |
| Total provider tokens | 77,565 | 70,765 |
| Tokens per correct answer | 25,855 | 10,109 |
| Elapsed seconds, all attempts | 136.96 | 92.58 |
| Elapsed seconds per correct answer | 45.65 | 13.23 |
| Tool queries including invalidated attempts | 11 | 12 |

`maple/deepseek-v4-1-flash`, low thinking, one pair per question, counterbalanced order, identical menus, at most three queries, same JS/TS tracer on both arms. `model-scores.json` lists the 16 scored answers' classes; `provider-accounting.json` counts provider `totalTokens` once, including cached input. The first trace-path attempts failed because the harness pointed at a nonexistent directory: their costs count, but only valid reruns were scored. In the candidate arm the model still misread the negative taint case. The indexed build reproduced all 16 model-visible menu responses byte-for-byte (`model-menu-replay.json`). The panel is not a measurement of the two Python tracer PRs. Wall time here includes the model; it is not cgg CLI latency.

For CLI latency, `real-library-latency.json` retains all 60 timed samples per arm per input: release processes, `--jobs 1 -t json`, rotating order and an A/A control. Combined graph median latency was **+0.52%** on js-yaml/lib, **+0.33%** on yaml-cpp/src and **+0.84%** on fastjson/util. These inputs did not demonstrate a general CLI speedup. See `../indexed-composed-dense.json` for the separate *index-only* dense-input comparison.

## Isolated checks

- **JS/TS callback correctness:** `isolated-callback-scores.json` records the release and #34 results for the six hashed `callback-fixtures`. Run each graph producer from each fixture directory with `. --reference-edges -t json -o /tmp/callback-graph.json`; feed that file to the same #33 `cgg-taint-trace` with `--source 'produce$@return' --sink 'collect$@#0' -t json --no-fail` in that directory. A pass requires the exact sink lines **and** `stats.complete == true`; an incomplete true finding is not a pass. Three fixtures expect findings and three expect none.
- **Correct callers/targets:** `cpp-owner-{A,B}.mmd` and `dispatch-{A,B}.mmd` are full stdout from released cgg and the respective standalone PR on the same input, `cgg . --locations` (Java adds `--dynamic-dispatch`). Count owner identity at the two LLVM call sites or check each Java target against its own package; do not score all projects from those counts.
- **Directed witness size:** copy `path-fixture.py` as `m.py` in an otherwise empty directory. From that directory run the #37 binary as `cgg . --locations` and `cgg . --locations --path-from '^m\.top$' --path-to '^m\.target$'`. The complete Mermaid stdout is `path-full.mmd` (216 bytes) and `path-witness.mmd` (107 bytes), including final newlines. This is output size, **not** token usage or measured speed.
