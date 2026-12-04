#!/usr/bin/env bash
# Default-output A/B: the PR build must print byte-identical mermaid and
# --dead-code JSON to upstream main when no taint flag is given.
# Usage: graph_ab.sh MAIN_BIN PR_BIN TREE...
set -euo pipefail
main_bin=$1 pr_bin=$2
shift 2
out=$(mktemp -d)
for tree in "$@"; do
  for side in main pr; do
    bin=$main_bin
    [ "$side" = pr ] && bin=$pr_bin
    "$bin" "$tree" -q -o "$out/$side.mmd" 2>/dev/null
    "$bin" "$tree" -q --dead-code --no-graph --dead-code-format json \
      --dead-code-report "$out/$side-dead.json" 2>/dev/null
  done
  mermaid=$(cmp -s "$out/main.mmd" "$out/pr.mmd" && echo identical || echo DIFFERENT)
  dead=$(cmp -s "$out/main-dead.json" "$out/pr-dead.json" && echo identical || echo DIFFERENT)
  echo "$tree: mermaid $mermaid; dead-code $dead"
done
rm -rf "$out"
