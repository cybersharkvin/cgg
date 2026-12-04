import json,subprocess,time
from pathlib import Path
R=Path('/tmp/kimi-review/probes/caps');R.mkdir(parents=True,exist_ok=True)
B='<scratch>/cgg-pr-target/release/cgg'
def run(name,code,rules,cmd_extra=None):
 p=R/(name+'.py');p.write_text(code);rp=R/(name+'.json');rp.write_text(json.dumps(rules,indent=2))
 cmd=[B,str(p),'--lang','python','--jobs','1','--taint-rules',str(rp),'--taint-format','json','--no-graph','-q']
 t=time.perf_counter()
 try:
  x=subprocess.run(cmd,capture_output=True,text=True,timeout=30);d=json.loads(x.stdout) if x.stdout.strip() else {};print(name,{'exit':x.returncode,'seconds':round(time.perf_counter()-t,3),'findings':len(d.get('findings',[])),'stats':d.get('stats'),'limitations':d.get('limitations'),'stderr':x.stderr[:500]});(R/(name+'.out.json')).write_text(json.dumps(d,indent=2))
 except subprocess.TimeoutExpired:print(name,'TIMEOUT')
# 100 independent rule/source labels joined into one sink argument.
n=100
rules={'rules':[{'id':f'r{i}','sources':[f'source{i}$@return'],'sinks':['sink$@#0']} for i in range(n)]}
code='\n'.join([f'def source{i}(): return {i}' for i in range(n)])+'\ndef sink(x): pass\ndef main():\n    value = '+ ' + '.join(f'source{i}()' for i in range(n))+'\n    sink(value)\n'
run('labels_100',code,rules)
# More than 48 access-path fields; the newest overflow is widened to root.
pairs=[]
for i in range(60):pairs.append(f'"k{i}": source()' if i==59 else f'"k{i}": ""')
code='def source(): return input()\ndef sink(x): pass\ndef main():\n    d = {'+','.join(pairs)+'}\n    sink(d["k0"])\n    sink(d["k59"])\n'
rules={'rules':[{'id':'r','sources':['source$@return'],'sinks':['sink$@#0']}]}
run('fields_60',code,rules)
# More than 16 indexed fields, then an exact read of an early clean slot.
code='def source(): return input()\ndef sink(x): pass\ndef main():\n    xs = ['+','.join(['""']*19+['source()'])+']\n    sink(xs[0])\n    sink(xs[19])\n'
run('indexes_20',code,rules)
# Nine callable alternatives; insertion order determines which target is dropped.
alt='    if selector == 0:\n        f = f0\n'
for i in range(1,9):alt+=f'    elif selector == {i}:\n        f = f{i}\n'
alt+='    else:\n        f = f0\n'
code='\n'.join([f'def f{i}(): return source()' if i==8 else f'def f{i}(): return ""' for i in range(9)])+'\ndef source(): return input()\ndef sink(x): pass\ndef main(selector):\n'+alt+'    sink(f())\n'
run('callables_9',code,rules)
