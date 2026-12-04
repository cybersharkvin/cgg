#!/usr/bin/env python3
"""Bounded CLI timings, direct report aggregation, and default-output A/B checks."""
import hashlib
import json
import os
import statistics
import subprocess
import time
from pathlib import Path
HERE = Path(__file__).resolve().parent
SCRATCH = HERE.parents[1]
BINS = {'v5': SCRATCH/'cgg-pr-target/release/cgg', 'v3': SCRATCH/'cgg-pr-target-v3/release/cgg', 'main': SCRATCH/'cgg-pr-target-main/release/cgg'}
FIXTURES = SCRATCH/'pyre-check/source/interprocedural_analyses/taint/test/integration'
FLAGS = ['--lang','python','--jobs','1','--taint-source',r'(^|\.)source$@return','--taint-sink','sink$@#0','--taint-format','json','--no-graph','-q']
HEADER = "def source(): return 'tainted'\ndef sink(x): pass\n"
PERF = HERE/'performance'
PERF.mkdir(exist_ok=True)
programs = []
for n in (8, 16, 32):
    lines = ['def entry(flag):', '    x = source()']
    for i in range(n):
        lines.append('    '*(i+1)+'try:')
        lines.append('    '*(i+2)+'if flag: return x')
    lines.append('    '*(n+1)+'return x')
    for i in reversed(range(n)):
        lines.append('    '*(i+1)+'finally:')
        lines.append('    '*(i+2)+'x = x')
    lines += ['def root(flag): sink(entry(flag))']
    programs.append((f'finally_branch_{n}', '\n'.join(lines)))
for n in (16, 64, 128):
    lines = ['def entry(flag):'] + [f"    a{i} = ['']" for i in range(n)]
    lines += ['    for iteration in range(2):']
    for i in range(n):
        lines += [f'        b{i} = a{i}', f'        if flag: b{i} = a{(i+1)%n}']
    lines += ['        b0[0] = source()', '    sink(a0[0])']
    programs.append((f'alias_loop_{n}', '\n'.join(lines)))
for n in (8, 32, 64):
    lines = ['async def f0(x): return x']
    lines += [f'async def f{i}(x): return await f{i-1}(x)' for i in range(1,n)]
    lines += [f'async def entry(): sink(await f{n-1}(source()))']
    programs.append((f'await_chain_{n}', '\n'.join(lines)))
for n in (16, 64, 128):
    lines = ['def apply(f): return f()', 'def entry():', '    x = source()']
    for i in range(n):
        lines += [f'    def f{i}(): return x', f'    sink(apply(f{i}))']
    programs.append((f'closures_{n}', '\n'.join(lines)))
for name, body in programs:
    (PERF/(name+'.py')).write_text(HEADER+body+'\n')
rows=[]
for name, _ in programs:
    for version in ('v3','v5'):
        cmd=[str(BINS[version]), str(PERF/(name+'.py'))]+FLAGS
        t=time.perf_counter()
        try:
            p=subprocess.run(cmd, capture_output=True, text=True, timeout=4)
            row={'case':name,'version':version,'seconds':time.perf_counter()-t,'exit':p.returncode,'stderr':p.stderr}
            try:
                d=json.loads(p.stdout)
                row.update(findings=len(d['findings']),stats=d['stats'])
            except ValueError: row['stdout']=p.stdout
        except subprocess.TimeoutExpired:
            row={'case':name,'version':version,'seconds':time.perf_counter()-t,'error':'TIMEOUT 4s'}
        rows.append(row)
        print(json.dumps(row),flush=True)
for name in ('alias_chain_10000','deep_finally_400','deep_finally_return_400','many_branches_500','alias_fanout_rebind_1000'):
    path=SCRATCH/'pysa-bench/kimi-probes-2/pathology'/(name+'.py')
    for version in ('v3','v5'):
        cmd=[str(BINS[version]),str(path)]+FLAGS
        t=time.perf_counter()
        p=subprocess.run(cmd,capture_output=True,text=True,timeout=4)
        row={'case':name,'version':version,'seconds':time.perf_counter()-t,'exit':p.returncode}
        rows.append(row)
        print(json.dumps(row),flush=True)
(HERE/'performance-results.json').write_text(json.dumps(rows,indent=2)+'\n')
# Timing uses already-generated rules: no adapter/parsing/scoring overhead.
rules=sorted((HERE/'corpus-v5/reports').glob('*/rules.json'))
timing={'load_average':os.getloadavg(),'count':len(rules),'samples':{}}
for version in ('v3','v5'):
    samples=[]
    for repeat in range(5):
        t=time.perf_counter()
        for rule in rules:
            cmd=[str(BINS[version]),str(FIXTURES/(rule.parent.name+'.py')),'--lang','python','--jobs','1','--taint-rules',str(rule),'--taint-format','json','--no-graph','-q']
            subprocess.run(cmd,stdout=subprocess.DEVNULL,stderr=subprocess.PIPE,check=True,timeout=4)
        samples.append(time.perf_counter()-t)
    timing['samples'][version]=samples
    print('TIMING',version,samples,'median',statistics.median(samples),flush=True)
(HERE/'timings.json').write_text(json.dumps(timing,indent=2)+'\n')
# Same paths for both binaries; taint off, default graph and dead-code JSON.
AB=HERE/'graph-ab'
AB.mkdir(exist_ok=True)
ab=[]
for label,path in [('pysa',FIXTURES),('crates',SCRATCH/'cgg-pr/crates')]:
    for mode,extra in [('mermaid',[]),('dead-code',['--dead-code','--dead-code-format','json','--no-graph'])]:
        hashes={}
        for version in ('main','v5'):
            cmd=[str(BINS[version]),str(path),'--jobs','1','-q']+extra
            p=subprocess.run(cmd,capture_output=True,timeout=15)
            # dead-code report uses stderr in no-output mode on this CLI.
            output=p.stdout+p.stderr if mode=='dead-code' else p.stdout
            (AB/f'{label}-{mode}-{version}.out').write_bytes(output)
            hashes[version]=hashlib.sha256(output).hexdigest()
            ab.append({'tree':label,'mode':mode,'version':version,'exit':p.returncode,'sha256':hashes[version],'bytes':len(output),'command':cmd})
        print('AB',label,mode,'identical',hashes['main']==hashes['v5'],hashes,flush=True)
(HERE/'graph-ab.json').write_text(json.dumps(ab,indent=2)+'\n')
reports=list((HERE/'corpus-v5/reports').glob('*/report.json'))
unique=set()
for report in reports:
    for f in json.loads(report.read_text())['findings']:
        unique.add((report.parent.name,f.get('callable'),f.get('path'),f.get('line')))
print('UNIQUE',len(unique),'REPORTS',len(reports))
(HERE/'unique-count.json').write_text(json.dumps({'unique_records':len(unique),'reports':len(reports),'key':['fixture','callable','path','line']})+'\n')
