# Re-timing of the repositories `perf-compare.sh` showed above +5%

`perf-compare-v6.md` lists 13 repositories with a baseline of at least
150 ms that moved by more than +5% (median of 3 runs, load 5.9–9.7).
Each was re-timed with 7 alternating paired samples per binary, after
one warm-up run of each:

- `main`: `cgg 0.15.0 (dev gd66e380)`
- PR: `cgg 0.15.0 (dev gd66e380+d0e17446)`

Command for each binary: `cgg <repo> -t json -o /dev/null --no-update-check`.
Taint was off (the default). Load average was about 10 during the run.

| Repository | main | PR | delta |
|---|---|---|---|
| app-libchecker-gradle | 493 ms | 489 ms | -0.9% |
| app-ombi-quartz | 663 ms | 659 ms | -0.6% |
| app-bookworm-agentframework | 670 ms | 678 ms | +1.2% |
| app-chaskiq-graphql | 282 ms | 284 ms | +0.7% |
| app-swate-saturn | 750 ms | 732 ms | -2.3% |
| app-rocketchat-reactnative | 795 ms | 784 ms | -1.5% |
| app-concordium-gotham | 396 ms | 403 ms | +1.7% |
| app-canine-mcpruby | 357 ms | 356 ms | -0.2% |
| app-solidinvoice-mcpphp | 600 ms | 589 ms | -1.8% |
| app-mom6-esmf | 396 ms | 390 ms | -1.4% |
| app-opengamepadui-gdext | 398 ms | 399 ms | +0.2% |
| app-vernissage-vaporqueues | 324 ms | 325 ms | +0.5% |
| app-codegraph-rig | 207 ms | 208 ms | +0.2% |
| **Total** | **6,331 ms** | **6,296 ms** | **-0.6%** |

None reproduces. With taint off, the PR adds two option checks and one
branch, and the default output is byte-identical (`graph_ab.sh`).
