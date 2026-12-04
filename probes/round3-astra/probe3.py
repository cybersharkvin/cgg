#!/usr/bin/env python3
"""Usage: probe3.py BIN [NAME_SUBSTRING] [--out PATH]. Main has no taint mode: N/A."""
import argparse
import json
import subprocess
import time
from collections import defaultdict
from pathlib import Path

HERE = Path(__file__).resolve().parent
p = argparse.ArgumentParser()
p.add_argument('bin')
p.add_argument('only', nargs='?', default='')
p.add_argument('--out', type=Path)
p.add_argument('--manifest', default='all.json')
a = p.parse_args()
binary = str(Path(a.bin).resolve())
rows = []
groups = defaultdict(lambda: [0, 0])
for spec in json.loads((HERE / a.manifest).read_text()):
    if a.only not in spec['name']:
        continue
    cmd = [binary, str(HERE / spec['file']), '--lang', 'python', '--jobs', '1',
           '--taint-source', r'(^|\.)source$@return', '--taint-sink', 'sink$@#0',
           '--taint-format', 'json', '--no-graph', '-q']
    started = time.perf_counter()
    try:
        result = subprocess.run(cmd, capture_output=True, text=True, timeout=4)
        row = dict(spec, seconds=time.perf_counter() - started, exit=result.returncode,
                   stderr=result.stderr, command=cmd)
        try:
            doc = json.loads(result.stdout)
            row.update(findings=len(doc['findings']), stats=doc['stats'], report=doc)
            row['pass'] = (row['findings'] > 0) == bool(spec['want']) and result.returncode == 0
        except (ValueError, KeyError):
            row.update(error=result.stdout, **{'pass': False})
    except subprocess.TimeoutExpired:
        row = dict(spec, seconds=time.perf_counter() - started, error='TIMEOUT 4s', **{'pass': False})
    rows.append(row)
    groups[row['group']][0] += int(row['pass'])
    groups[row['group']][1] += 1
    if not row['pass']:
        print(f"FAIL {row['name']}: want={row['want']} got={row.get('findings', row.get('error'))} complete={row.get('stats', {}).get('complete')} wall={row['seconds']:.4f}s")
    if 'unexpected argument' in row.get('stderr', '') and '--taint-source' in row['stderr']:
        print('N/A: binary has no taint interface; no semantic score assigned')
        break
for name, (ok, total) in sorted(groups.items()):
    print(f'{name}: {ok}/{total}')
print(f"TOTAL {sum(r['pass'] for r in rows)}/{len(rows)} wall={sum(r['seconds'] for r in rows):.4f}s")
if a.out:
    a.out.write_text(json.dumps({'binary': binary, 'groups': dict(groups), 'rows': rows}, indent=2) + '\n')
