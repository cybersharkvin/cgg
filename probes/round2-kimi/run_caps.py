import json,subprocess
from pathlib import Path
BIN='.scratch/cgg-pr-target/release/cgg'
ROOT=Path('/tmp/kimi-review2/caps');ROOT.mkdir(exist_ok=True)
STUB='def source():\n    return input()\n\ndef sink(value):\n    pass\n\n'
cases={}
rules={'rules':[{'id':f'r{i}','sources':['source$@return'],'sinks':['sink$@#0']} for i in range(100)]}
cases['labels100']=(STUB+'sink(source())\n',rules)
body=''.join(f"def f{i}():\n    return ''\n\n" for i in range(9))
body+="def f9():\n    return source()\n\ndef main(flag):\n    f = f0\n"
body+=''.join(f"    if flag == {i}:\n        f = f{i}\n" for i in range(1,10))
body+='    sink(f())\n'
cases['callables10']=(STUB+body,None)
d=', '.join(f"'k{i}': "+("source()" if i==59 else "''") for i in range(60))
cases['fields60']=(STUB+f"def f():\n    value = {{{d}}}\n    sink(value['k59'])\n    sink(value['k0'])\nf()\n",None)
xs=', '.join('source()' if i==19 else "''" for i in range(20))
cases['indices20']=(STUB+f"def f():\n    value = [{xs}]\n    sink(value[19])\n    sink(value[0])\nf()\n",None)
closures='''def outer():
    x = source()
    def a():
        def b():
            def c():
                def d():
                    return x
                return d()
            return c()
        return b()
    return a()
sink(outer())
'''
cases['function_inline_depth4']=(STUB+closures,None)
for name,(src,ruleset) in cases.items():
 p=ROOT/f'{name}.py';p.write_text(src)
 cmd=[BIN,str(p),'--lang','python','--jobs','1','--taint-format','json','--no-graph','-q']
 if ruleset:
  rp=ROOT/f'{name}.rules.json';rp.write_text(json.dumps(ruleset));cmd += ['--taint-rules',str(rp)]
 else:
  cmd += ['--taint-source',r'(^|\.)source$@return','--taint-sink','sink$@#0']
 run=subprocess.run(cmd,capture_output=True,text=True,timeout=30)
 if run.returncode:
  print(name,'ERROR',run.returncode,run.stderr);continue
 doc=json.loads(run.stdout);(ROOT/f'{name}.json').write_text(json.dumps(doc,indent=2))
 print(name,'findings',len(doc['findings']),'complete',doc['stats']['complete'],'truncations',doc['stats']['truncations'],'first_limitation',doc['limitations'][0])
