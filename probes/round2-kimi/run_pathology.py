import json,subprocess,time
from pathlib import Path
BIN='.scratch/cgg-pr-target/release/cgg';ROOT=Path('/tmp/kimi-review2/pathology');ROOT.mkdir(exist_ok=True)
STUB='def source():\n    return input()\n\ndef sink(value):\n    pass\n\n'
def run(name,src,want=True,timeout=20):
 p=ROOT/f'{name}.py';p.write_text(STUB+src)
 cmd=[BIN,str(p),'--lang','python','--jobs','1','--taint-source',r'(^|\.)source$@return','--taint-sink','sink$@#0','--taint-format','json','--no-graph','-q']
 t=time.perf_counter()
 try:r=subprocess.run(cmd,capture_output=True,text=True,timeout=timeout)
 except subprocess.TimeoutExpired:
  print(name,'TIMEOUT',timeout,flush=True);return
 dt=time.perf_counter()-t
 try:d=json.loads(r.stdout);hits=len(d['findings']);complete=d['stats']['complete']
 except Exception:hits=None;complete=None
 print(name,'exit',r.returncode,'seconds',round(dt,4),'hits',hits,'expected',1 if want else 0,'complete',complete,'stderr',r.stderr[-160:].replace('\n',' '),flush=True)
for n in [50,100,200,400]:
 src='def f():\n'+''.join('    '*(i+1)+'if True:\n' for i in range(n))+'    '*(n+1)+'sink(source())\n'
 run(f'deep_if_{n}',src)
for n in [100,500,1000,2000]:
 src="def f():\n    a0 = ['']\n"+''.join(f'    a{i} = a{i-1}\n' for i in range(1,n+1))+f"    a{n}[0] = source()\n    sink(a0[0])\nf()\n"
 run(f'alias_chain_{n}',src)
for n in [100,500,1000]:
 src="def f():\n    a = ['']\n"+''.join(f'    b{i} = a\n' for i in range(n))+"    a = ['']\n    b0[0] = source()\n    sink(b0[0])\nf()\n"
 run(f'alias_fanout_rebind_{n}',src)
for n in [50,200,500]:
 src="def f(flag):\n"+''.join(f"    v{i} = ''\n" for i in range(n))+''.join(f"    if flag:\n        x = source()\n    else:\n        x = ''\n" for _ in range(3))+"    sink(x)\nf(True)\n"
 run(f'wide_env_branches_{n}',src)
