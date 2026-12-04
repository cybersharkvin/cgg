exec(open('/tmp/kimi-review2/run_pathology.py').read().split('for n in [50,100,200,400]:')[0])
for n in [50,200,500]:
 src="def f(flag):\n"+''.join(f"    v{i} = ''\n" for i in range(20))+''.join("    if flag:\n        x = source()\n    else:\n        x = ''\n" for _ in range(n))+"    sink(x)\nf(True)\n"
 run(f'many_branches_{n}',src,timeout=30)
for n in [50,100,200,400]:
 def nest(i,indent):
  return ' '*indent+'try:\n'+ (nest(i+1,indent+4) if i<n else ' '*(indent+4)+'pass\n')+' '*indent+'finally:\n'+' '*(indent+4)+'pass\n'
 src='def f():\n'+nest(0,4)+'    sink(source())\n'
 run(f'deep_finally_{n}',src,timeout=30)
for n in [50,200,400]:
 def nest_return(i,indent):
  return ' '*indent+'try:\n'+ (nest_return(i+1,indent+4) if i<n else ' '*(indent+4)+'return source()\n')+' '*indent+'finally:\n'+' '*(indent+4)+'pass\n'
 src='def f():\n'+nest_return(0,4)+'sink(f())\n'
 run(f'deep_finally_return_{n}',src,timeout=30)
for n in []:
 src="def f():\n    a0 = ['']\n"+''.join(f'    a{i} = a{i-1}\n' for i in range(1,n+1))+f"    a{n}[0] = source()\n    sink(a0[0])\nf()\n"
 run(f'alias_chain_{n}',src,timeout=30)
