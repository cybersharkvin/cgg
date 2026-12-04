exec(open('/tmp/kimi-review/run_probes.py').read().split('results=[]')[0])
CASES={
'closure_late_clean_neg':(False,'def main():\n    x = source()\n    f = lambda: x\n    x = ""\n    sink(f())'),
'closure_late_taint_pos':(True,'def main():\n    x = ""\n    f = lambda: x\n    x = source()\n    sink(f())'),
'closure_function_late_clean_neg':(False,'def main():\n    x = source()\n    def f():\n        return x\n    x = ""\n    sink(f())'),
'closure_function_late_taint_pos':(True,'def main():\n    x = ""\n    def f():\n        return x\n    x = source()\n    sink(f())'),
'closure_returned_late_clean_neg':(False,'def outer():\n    x = source()\n    def f():\n        return x\n    x = ""\n    return f\ndef main():\n    sink(outer()())'),
'closure_returned_late_taint_pos':(True,'def outer():\n    x = ""\n    def f():\n        return x\n    x = source()\n    return f\ndef main():\n    sink(outer()())'),
'finally_return_override_neg':(False,'def helper():\n    try:\n        return source()\n    finally:\n        return ""\ndef main():\n    sink(helper())'),
'finally_return_source_pos':(True,'def helper():\n    try:\n        return ""\n    finally:\n        return source()\ndef main():\n    sink(helper())'),
'exception_binding_pos':(True,'def main():\n    try:\n        raise ValueError(source())\n    except ValueError as error:\n        sink(error)'),
'future_assignment_neg':(False,'def main():\n    x = ""\n    sink(x)\n    x = source()'),
'loop_backedge_pos':(True,'def main(xs):\n    x = ""\n    for _ in xs:\n        sink(x)\n        x = source()'),
'alias_list_direct_mutation_pos':(True,'def mutate(a):\n    a[0] = source()\ndef main():\n    original = [""]\n    mutate(original)\n    sink(original[0])'),
'alias_object_method_pos':(True,'class Box:\n    def set(self, value):\n        self.value = value\n    def get(self):\n        return self.value\ndef main():\n    a = Box()\n    b = a\n    b.set(source())\n    sink(a.get())'),
'alias_clean_through_other_neg':(False,'def main():\n    a = [source()]\n    b = a\n    b[0] = ""\n    sink(a[0])'),
'class_attribute_via_instance_pos':(True,'class Box:\n    value = ""\ndef main():\n    Box.value = source()\n    b = Box()\n    sink(b.value)'),
'class_inherited_attribute_pos':(True,'class Base:\n    value = ""\nclass Child(Base):\n    pass\ndef main():\n    Base.value = source()\n    sink(Child.value)'),
'context_manager_enter_pos':(True,'class Manager:\n    def __enter__(self):\n        return source()\n    def __exit__(self, *args):\n        pass\ndef main():\n    with Manager() as x:\n        sink(x)'),
'async_unawaited_identity_neg':(False,'async def identity_async(x):\n    return x\ndef main():\n    sink(identity_async(source()))'),
'async_stored_await_pos':(True,'async def identity_async(x):\n    return x\nasync def main():\n    task = identity_async(source())\n    sink(await task)'),
'generator_next_pos':(True,'def gen():\n    yield source()\ndef main():\n    sink(next(gen()))'),
'generator_yield_from_pos':(True,'def gen():\n    yield source()\ndef relay():\n    yield from gen()\ndef main():\n    sink(next(relay()))'),
'zip_unpack_pos':(True,'def main():\n    for x, y in zip([source()], [""]):\n        sink(x)'),
'enumerate_unpack_pos':(True,'def main():\n    for i, x in enumerate([source()]):\n        sink(x)'),
'dict_unpack_merge_pos':(True,'def main():\n    left = {"x": source()}\n    right = {**left, "y": ""}\n    sink(right["x"])'),
'dict_unpack_overwrite_neg':(False,'def main():\n    left = {"x": source()}\n    right = {**left, "x": ""}\n    sink(right["x"])'),
'list_splat_pos':(True,'def main():\n    left = [source()]\n    right = [*left, ""]\n    sink(right[0])'),
'list_splat_overwrite_neg':(False,'def main():\n    left = [source()]\n    right = [*left]\n    right[0] = ""\n    sink(right[0])'),
'args_sink_star_literal_pos':(True,'def main():\n    sink(*[source()])'),
'kwargs_sink_expansion_literal_pos':(True,'def main():\n    sink(**{"x": source()})'),
'args_helper_return_star_pos':(True,'def forward(*args):\n    return args\ndef main():\n    sink(forward(source())[0])'),
'kwargs_helper_return_pos':(True,'def forward(**kwargs):\n    return kwargs\ndef main():\n    sink(forward(x=source())["x"])'),
'walrus_comprehension_scope_clean_neg':(False,'def main():\n    y = ""\n    values = [(y := "") for _ in [source()]]\n    sink(y)'),
'fstring_format_spec_sanitized_neg':(False,'def main(value):\n    sink(f"{value:{clean(source())}}")'),
'call_site_context_clean_neg':(False,'def relay(x):\n    return x\ndef main():\n    tainted = relay(source())\n    clean_value = relay("")\n    sink(clean_value)'),
'call_site_context_sink_one':(True,'def check(x):\n    sink(x)\ndef main():\n    check(source())\n    check("")'),
'recursion_unbounded_sum_pos':(True,'def rec(x, n):\n    return x if n == 0 else rec(x, n - 1) + ""\ndef main():\n    sink(rec(source(), 20))'),
'recursion_mutation_pos':(True,'def rec(box, n):\n    if n == 0:\n        box.value = source()\n        return\n    rec(box, n - 1)\nclass Box:\n    pass\ndef main():\n    box = Box()\n    rec(box, 4)\n    sink(box.value)'),
'dataclass_field_pos':(True,'from dataclasses import dataclass\n@dataclass\nclass Box:\n    value: str\n    other: str\ndef main():\n    box = Box(source(), "")\n    sink(box.value)'),
'dataclass_sibling_neg':(False,'from dataclasses import dataclass\n@dataclass\nclass Box:\n    value: str\n    other: str\ndef main():\n    box = Box(source(), "")\n    sink(box.other)'),
'namedtuple_sibling_neg':(False,'from typing import NamedTuple\nclass Box(NamedTuple):\n    value: str\n    other: str\ndef main():\n    box = Box(source(), "")\n    sink(box.other)'),
'typed_dict_sibling_neg':(False,'from typing import TypedDict\nclass Box(TypedDict):\n    value: str\n    other: str\ndef main():\n    box = Box(value=source(), other="")\n    sink(box["other"])'),
}
results=[]
for name,(expected,body) in CASES.items():
 path=ROOT/(name+'.py');path.write_text(PRELUDE+'\n'+body+'\n');cmd=[BIN,str(path),'--lang','python','--jobs','1','--taint-source','source$@return','--taint-sink','sink$@#0','--taint-format','json','--no-graph','-q']
 if name.startswith('fstring_format_spec_sanitized'):cmd+=['--taint-sanitizer','clean$@return']
 start=time.perf_counter()
 try:
  p=subprocess.run(cmd,capture_output=True,text=True,timeout=8);elapsed=time.perf_counter()-start
  try:doc=json.loads(p.stdout) if p.stdout.strip() else {}
  except Exception as e:doc={'parse_error':str(e),'stdout':p.stdout[:1000]}
  n=len(doc.get('findings',[]));actual=n>0
  ok=actual==expected and p.returncode==0
  if name=='call_site_context_sink_one':ok=n==1
  results.append({'name':name,'expected':expected,'actual':actual,'findings':n,'ok':ok,'exit':p.returncode,'seconds':round(elapsed,4),'converged':doc.get('stats',{}).get('converged'),'limitations':doc.get('limitations'),'stderr':p.stderr[:500],'parse_error':doc.get('parse_error'),'sample':doc.get('findings',[None])[0] if n else None})
 except subprocess.TimeoutExpired as e:results.append({'name':name,'expected':expected,'actual':'timeout','findings':None,'ok':False,'exit':'timeout','seconds':round(time.perf_counter()-start,4),'stderr':str(e)})
Path('/tmp/kimi-review/probe-results2.json').write_text(json.dumps(results,indent=2))
print(f'total={len(results)} mismatches={sum(not r["ok"] for r in results)}')
for r in results:
 if not r['ok']:print(json.dumps(r))
