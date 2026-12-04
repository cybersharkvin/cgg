import json, subprocess, time
from pathlib import Path
ROOT=Path('/tmp/kimi-review/probes/suite'); ROOT.mkdir(parents=True,exist_ok=True)
BIN='<scratch>/cgg-pr-target/release/cgg'
PRELUDE='''\ndef source():\n    return input()\ndef sink(x):\n    pass\ndef clean(x):\n    return str(x)\ndef identity(x):\n    return x\n'''
CASES={
# branch joins / overwrites
'branch_if_join_pos':(True,'def main(flag):\n    if flag:\n        x = source()\n    else:\n        x = ""\n    sink(x)'),
'branch_else_join_pos':(True,'def main(flag):\n    x = ""\n    if flag:\n        x = source()\n    sink(x)'),
'branch_both_clean_neg':(False,'def main(flag):\n    if flag:\n        x = ""\n    else:\n        x = "safe"\n    sink(x)'),
'branch_post_overwrite_neg':(False,'def main(flag):\n    if flag:\n        x = source()\n    x = ""\n    sink(x)'),
'branch_same_branch_overwrite_neg':(False,'def main(flag):\n    if flag:\n        x = source()\n        x = ""\n    else:\n        x = ""\n    sink(x)'),
'conditional_expr_pos':(True,'def main(flag):\n    x = source() if flag else ""\n    sink(x)'),
'bool_short_circuit_pos':(True,'def main(flag):\n    x = flag and source()\n    sink(x)'),
# loops
'loop_for_iterable_pos':(True,'def main():\n    for x in [source()]:\n        sink(x)'),
'loop_for_assignment_pos':(True,'def main(xs):\n    x = ""\n    for _ in xs:\n        x = source()\n    sink(x)'),
'loop_while_assignment_pos':(True,'def main(flag):\n    x = ""\n    while flag:\n        x = source()\n        break\n    sink(x)'),
'loop_post_overwrite_neg':(False,'def main(xs):\n    x = ""\n    for _ in xs:\n        x = source()\n    x = ""\n    sink(x)'),
'loop_same_iteration_overwrite_neg':(False,'def main(xs):\n    x = ""\n    for _ in xs:\n        x = source()\n        x = ""\n    sink(x)'),
'loop_for_else_pos':(True,'def main(xs):\n    x = ""\n    for _ in xs:\n        break\n    else:\n        x = source()\n    sink(x)'),
'loop_while_else_pos':(True,'def main(flag):\n    x = ""\n    while flag:\n        break\n    else:\n        x = source()\n    sink(x)'),
'loop_augmented_pos':(True,'def main(xs):\n    x = ""\n    for _ in xs:\n        x += source()\n    sink(x)'),
# exceptions
'exception_try_to_handler_pos':(True,'def main():\n    x = ""\n    try:\n        x = source()\n        raise ValueError()\n    except ValueError:\n        sink(x)'),
'exception_source_in_handler_pos':(True,'def main():\n    try:\n        pass\n    except ValueError:\n        x = source()\n        sink(x)'),
'exception_finally_pos':(True,'def main():\n    x = ""\n    try:\n        x = source()\n    finally:\n        sink(x)'),
'exception_else_pos':(True,'def main():\n    x = ""\n    try:\n        x = source()\n    except ValueError:\n        pass\n    else:\n        sink(x)'),
'exception_overwrite_in_handler_neg':(False,'def main():\n    x = ""\n    try:\n        x = source()\n        raise ValueError()\n    except ValueError:\n        x = ""\n        sink(x)'),
'exception_after_overwrite_neg':(False,'def main():\n    x = ""\n    try:\n        x = source()\n        raise ValueError()\n    except ValueError:\n        pass\n    x = ""\n    sink(x)'),
'exception_return_finally_pos':(True,'def helper():\n    try:\n        return source()\n    finally:\n        pass\ndef main():\n    sink(helper())'),
# aliases
'alias_local_pos':(True,'def main():\n    x = source()\n    y = x\n    sink(y)'),
'alias_list_element_pos':(True,'def main():\n    a = [""]\n    b = a\n    b[0] = source()\n    sink(a[0])'),
'alias_dict_element_pos':(True,'def main():\n    a = {"x": ""}\n    b = a\n    b["x"] = source()\n    sink(a["x"])'),
'alias_attribute_pos':(True,'class Box:\n    pass\ndef main():\n    a = Box()\n    b = a\n    b.value = source()\n    sink(a.value)'),
'alias_parameter_mutation_pos':(True,'def mutate(a):\n    a[0] = source()\ndef main():\n    original = [""]\n    alias = original\n    mutate(alias)\n    sink(original[0])'),
'alias_tuple_unpack_pos':(True,'def main():\n    x = source()\n    a, b = (x, "")\n    sink(a)'),
'alias_star_unpack_pos':(True,'def main():\n    first, *rest = [1, source(), 3]\n    sink(rest[0])'),
'alias_chained_assignment_pos':(True,'def main():\n    a = b = source()\n    sink(b)'),
# containers
'container_list_append_pop_pos':(True,'def main():\n    xs = []\n    xs.append(source())\n    sink(xs.pop())'),
'container_list_extend_pos':(True,'def main():\n    xs = []\n    xs.extend([source()])\n    sink(xs[0])'),
'container_list_insert_pos':(True,'def main():\n    xs = [""]\n    xs.insert(0, source())\n    sink(xs[0])'),
'container_list_iadd_pos':(True,'def main():\n    xs = []\n    xs += [source()]\n    sink(xs[0])'),
'container_list_imul_pos':(True,'def main():\n    xs = [source()]\n    xs *= 2\n    sink(xs[1])'),
'container_dict_update_get_pos':(True,'def main():\n    d = {}\n    d.update({"x": source()})\n    sink(d.get("x"))'),
'container_dict_setdefault_pos':(True,'def main():\n    d = {}\n    d.setdefault("x", source())\n    sink(d["x"])'),
'container_dict_or_pos':(True,'def main():\n    d = {"x": ""} | {"x": source()}\n    sink(d["x"])'),
'container_dict_ior_pos':(True,'def main():\n    d = {"x": ""}\n    d |= {"x": source()}\n    sink(d["x"])'),
'container_dict_values_pos':(True,'def main():\n    d = {"x": source()}\n    for value in d.values():\n        sink(value)'),
'container_dict_items_pos':(True,'def main():\n    d = {"x": source()}\n    for key, value in d.items():\n        sink(value)'),
'container_dict_keys_pos':(True,'def main():\n    d = {source(): "safe"}\n    for key in d.keys():\n        sink(key)'),
'container_dict_get_default_pos':(True,'def main(d):\n    sink(d.get("missing", source()))'),
'container_dict_pop_default_pos':(True,'def main(d):\n    sink(d.pop("missing", source()))'),
'container_nested_list_pos':(True,'def main():\n    xs = [[source()]]\n    sink(xs[0][0])'),
'container_tuple_index_pos':(True,'def main():\n    pair = (source(), "")\n    sink(pair[0])'),
'container_sibling_key_neg':(False,'def main():\n    d = {"x": source(), "y": ""}\n    sink(d["y"])'),
'container_sibling_index_neg':(False,'def main():\n    xs = [source(), ""]\n    sink(xs[1])'),
'container_key_overwrite_neg':(False,'def main():\n    d = {"x": source()}\n    d["x"] = ""\n    sink(d["x"])'),
'container_list_index_overwrite_neg':(False,'def main():\n    xs = [source()]\n    xs[0] = ""\n    sink(xs[0])'),
# classes / inheritance
'class_instance_attribute_pos':(True,'class Box:\n    def set(self, value):\n        self.value = value\n    def get(self):\n        return self.value\ndef main():\n    b = Box()\n    b.set(source())\n    sink(b.get())'),
'class_class_attribute_pos':(True,'class Box:\n    value = ""\ndef main():\n    Box.value = source()\n    sink(Box.value)'),
'class_inherited_getter_pos':(True,'class Base:\n    def get(self):\n        return self.value\nclass Child(Base):\n    pass\ndef main():\n    c = Child()\n    c.value = source()\n    sink(c.get())'),
'class_super_call_pos':(True,'class Base:\n    def identity(self, x):\n        return x\nclass Child(Base):\n    def identity(self, x):\n        return super().identity(x)\ndef main():\n    sink(Child().identity(source()))'),
'class_override_return_pos':(True,'class Base:\n    def get(self):\n        return ""\nclass Child(Base):\n    def get(self):\n        return source()\ndef main(b: Base):\n    sink(b.get())'),
'class_staticmethod_pos':(True,'class C:\n    @staticmethod\n    def identity(x):\n        return x\ndef main():\n    sink(C.identity(source()))'),
'class_classmethod_pos':(True,'class C:\n    @classmethod\n    def identity(cls, x):\n        return x\ndef main():\n    sink(C.identity(source()))'),
'class_property_setter_pos':(True,'class Box:\n    @property\n    def value(self):\n        return self._value\n    @value.setter\n    def value(self, new):\n        self._value = new\ndef main():\n    b = Box()\n    b.value = source()\n    sink(b.value)'),
'class_dunder_str_pos':(True,'class Box:\n    def __init__(self, x):\n        self.x = x\n    def __str__(self):\n        return self.x\ndef main():\n    sink(str(Box(source())))'),
# closures / decorators
'closure_capture_pos':(True,'def main():\n    x = source()\n    def inner():\n        return x\n    sink(inner())'),
'closure_returned_pos':(True,'def outer(x):\n    def inner():\n        return x\n    return inner\ndef main():\n    sink(outer(source())())'),
'closure_nonlocal_pos':(True,'def outer():\n    x = ""\n    def set_value():\n        nonlocal x\n        x = source()\n    def get_value():\n        return x\n    set_value()\n    return get_value()\ndef main():\n    sink(outer())'),
'closure_late_binding_pos':(True,'def main():\n    x = source()\n    f = lambda: x\n    x = ""\n    sink(f())'),
'decorator_simple_pos':(True,'def deco(f):\n    def wrapper(*args, **kwargs):\n        return f(*args, **kwargs)\n    return wrapper\n@deco\ndef identity2(x):\n    return x\ndef main():\n    sink(identity2(source()))'),
'decorator_with_arguments_pos':(True,'def deco(arg):\n    def apply(f):\n        def wrapper(x):\n            return f(x)\n        return wrapper\n    return apply\n@deco("x")\ndef identity2(x):\n    return x\ndef main():\n    sink(identity2(source()))'),
'decorator_source_return_pos':(True,'def deco(f):\n    def wrapper(*args, **kwargs):\n        return source()\n    return wrapper\n@deco\ndef clean_function():\n    return ""\ndef main():\n    sink(clean_function())'),
'lambda_immediate_pos':(True,'def main():\n    sink((lambda x: x)(source()))'),
'lambda_returned_pos':(True,'def outer():\n    return lambda x: x\ndef main():\n    sink(outer()(source()))'),
# args / kwargs
'args_variadic_forward_pos':(True,'def forward(*args):\n    return args[0]\ndef main():\n    sink(forward(source()))'),
'args_variadic_sink_star_pos':(True,'def forward(*args):\n    sink(*args)\ndef main():\n    forward(source())'),
'args_variadic_index_pos':(True,'def forward(*args):\n    sink(args[1])\ndef main():\n    forward("", source())'),
'args_variadic_iteration_pos':(True,'def forward(*args):\n    for arg in args:\n        sink(arg)\ndef main():\n    forward(source())'),
'kwargs_forward_value_pos':(True,'def forward(**kwargs):\n    return kwargs["x"]\ndef main():\n    sink(forward(x=source()))'),
'kwargs_sink_expansion_pos':(True,'def forward(**kwargs):\n    sink(**kwargs)\ndef main():\n    forward(x=source())'),
'kwargs_mixed_forward_pos':(True,'def target(first, *, second):\n    sink(second)\ndef forward(*args, **kwargs):\n    target(*args, **kwargs)\ndef main():\n    forward("", second=source())'),
'args_keyword_binding_pos':(True,'def target(first, second):\n    sink(second)\ndef main():\n    target(second=source(), first="")'),
'args_default_source_pos':(True,'def target(x=source()):\n    sink(x)\ndef main():\n    target()'),
'args_default_clean_neg':(False,'def target(x=""):\n    sink(x)\ndef main():\n    target()'),
# async
'async_await_source_pos':(True,'async def asource():\n    return source()\nasync def main():\n    sink(await asource())'),
'async_await_identity_pos':(True,'async def identity_async(x):\n    return x\nasync def main():\n    sink(await identity_async(source()))'),
'async_generator_pos':(True,'async def agen():\n    yield source()\nasync def main():\n    async for x in agen():\n        sink(x)'),
'async_with_pos':(True,'class Manager:\n    async def __aenter__(self):\n        return source()\n    async def __aexit__(self, *args):\n        pass\nasync def main():\n    async with Manager() as x:\n        sink(x)'),
'async_unawaited_source_neg':(False,'async def asource():\n    return source()\ndef main():\n    sink(asource())'),
'async_comprehension_pos':(True,'async def agen():\n    yield source()\nasync def main():\n    values = [x async for x in agen()]\n    sink(values[0])'),
# comprehensions
'comprehension_list_pos':(True,'def main():\n    values = [source() for _ in range(2)]\n    sink(values[0])'),
'comprehension_list_iter_pos':(True,'def main():\n    values = [x for x in [source()]]\n    sink(values[0])'),
'comprehension_dict_value_pos':(True,'def main():\n    values = {"x": x for x in [source()]}\n    sink(values["x"])'),
'comprehension_dict_key_pos':(True,'def main():\n    values = {x: "safe" for x in [source()]}\n    for key in values:\n        sink(key)'),
'comprehension_set_pos':(True,'def main():\n    values = {x for x in [source()]}\n    sink(values.pop())'),
'comprehension_generator_pos':(True,'def main():\n    values = (x for x in [source()])\n    sink(next(values))'),
'comprehension_nested_pos':(True,'def main():\n    values = [y for x in [[source()]] for y in x]\n    sink(values[0])'),
'comprehension_scope_leak_neg':(False,'def main():\n    x = ""\n    values = [x for x in [source()]]\n    sink(x)'),
# fstrings
'fstring_direct_pos':(True,'def main():\n    sink(f"{source()}")'),
'fstring_variable_pos':(True,'def main():\n    value = source()\n    sink(f"prefix {value!r}")'),
'fstring_format_spec_pos':(True,'def main(value):\n    sink(f"{value:{source()}}")'),
'fstring_nested_pos':(True,'def main():\n    sink(f"{f\"{source()}\"}")'),
'fstring_join_pos':(True,'def main():\n    values = [source()]\n    sink(", ".join(f"{x}" for x in values))'),
# walrus
'walrus_if_pos':(True,'def main():\n    if (x := source()):\n        sink(x)'),
'walrus_while_pos':(True,'def main():\n    while (x := source()):\n        sink(x)\n        break'),
'walrus_comprehension_leak_pos':(True,'def main():\n    values = [(y := source()) for _ in range(1)]\n    sink(y)'),
'walrus_comprehension_filtered_pos':(True,'def main(xs):\n    values = [y for x in xs if (y := source())]\n    sink(values[0])'),
# recursion
'recursion_return_pos':(True,'def rec(x, n):\n    if n == 0:\n        return x\n    return rec(x, n - 1)\ndef main():\n    sink(rec(source(), 3))'),
'recursion_source_base_pos':(True,'def rec(n):\n    if n == 0:\n        return source()\n    return rec(n - 1)\ndef main():\n    sink(rec(3))'),
'recursion_mutual_pos':(True,'def even(x, n):\n    if n == 0:\n        return x\n    return odd(x, n - 1)\ndef odd(x, n):\n    if n == 0:\n        return x\n    return even(x, n - 1)\ndef main():\n    sink(even(source(), 4))'),
'recursion_sink_pos':(True,'def rec(x, n):\n    if n == 0:\n        sink(x)\n        return\n    rec(x, n - 1)\ndef main():\n    rec(source(), 3)'),
'recursion_no_base_pos':(True,'def rec(x):\n    sink(x)\n    return rec(x)\ndef main():\n    rec(source())'),
'recursion_clean_base_still_pos':(True,'def rec(x, n):\n    if n == 0:\n        return ""\n    if n == 1:\n        return x\n    return rec(x, n - 1)\ndef main():\n    sink(rec(source(), 4))'),
# sanitizer behavior
'sanitizer_return_neg':(False,'def main():\n    sink(clean(source()))'),
'sanitizer_before_source_pos':(True,'def main():\n    x = clean("")\n    x = source()\n    sink(x)'),
'sanitizer_unrelated_value_pos':(True,'def main():\n    x = source()\n    clean("")\n    sink(x)'),
'sanitizer_alias_neg':(False,'def main():\n    sanitize = clean\n    x = source()\n    sink(sanitize(x))'),
'sanitizer_double_neg':(False,'def main():\n    x = clean(source())\n    sink(identity(x))'),
'sanitizer_one_branch_pos':(True,'def main(flag):\n    x = source()\n    if flag:\n        x = clean(x)\n    sink(x)'),
'sanitizer_all_branches_neg':(False,'def main(flag):\n    x = source()\n    if flag:\n        x = clean(x)\n    else:\n        x = clean(x)\n    sink(x)'),
'sanitizer_then_new_source_pos':(True,'def main():\n    x = clean(source())\n    x = source()\n    sink(x)'),
}
results=[]
for name,(expected,body) in CASES.items():
    path=ROOT/(name+'.py'); path.write_text(PRELUDE+'\n'+body+'\n')
    cmd=[BIN,str(path),'--lang','python','--jobs','1','--taint-source','source$@return','--taint-sink','sink$@#0','--taint-format','json','--no-graph','-q']
    if name.startswith('sanitizer_'):
        cmd += ['--taint-sanitizer','clean$@return']
    start=time.perf_counter()
    try:
        p=subprocess.run(cmd,capture_output=True,text=True,timeout=8)
        elapsed=time.perf_counter()-start
        try: doc=json.loads(p.stdout) if p.stdout.strip() else {}
        except Exception as e: doc={'parse_error':str(e),'stdout':p.stdout[:1000]}
        n=len(doc.get('findings',[])); actual=n>0
        results.append({'name':name,'expected':expected,'actual':actual,'findings':n,'ok':actual==expected and p.returncode==0,'exit':p.returncode,'seconds':round(elapsed,4),'converged':doc.get('stats',{}).get('converged'),'stderr':p.stderr[:500],'parse_error':doc.get('parse_error'),'sample':doc.get('findings',[None])[0] if n else None})
    except subprocess.TimeoutExpired as e:
        results.append({'name':name,'expected':expected,'actual':'timeout','findings':None,'ok':False,'exit':'timeout','seconds':round(time.perf_counter()-start,4),'stderr':str(e)})
Path('/tmp/kimi-review/probe-results.json').write_text(json.dumps(results,indent=2))
print(f'total={len(results)} mismatches={sum(not r["ok"] for r in results)}')
for r in results:
    if not r['ok']:
        print(json.dumps(r))
