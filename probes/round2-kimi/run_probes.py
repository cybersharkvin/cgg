#!/usr/bin/env python3
import json, subprocess, sys, time
from pathlib import Path
BIN=sys.argv[1]
OUT=Path('/tmp/kimi-review2')
STUB='def source():\n    return input()\n\ndef sink(value):\n    pass\n\n'
cases=[]
def add(group,name,want,body,caps=None):
    cases.append(dict(group=group,name=name,want=want,body=body,caps=caps or []))

# Structured control flow, especially combinations not covered by the PR tests.
add('control','if_all_branches_return_neg',0,'def f(flag):\n    if flag:\n        return\n    else:\n        return\n    sink(source())\nf(True)\n')
add('control','try_else_skipped_by_return_neg',0,"def f():\n    try:\n        return\n    except ValueError:\n        pass\n    else:\n        sink(source())\nf()\n")
add('control','finally_raise_overrides_return_neg',0,"def f():\n    try:\n        return source()\n    finally:\n        raise ValueError()\ntry:\n    sink(f())\nexcept ValueError:\n    pass\n")
add('control','nested_finally_inner_source_outer_clean_neg',0,"def f():\n    try:\n        try:\n            return ''\n        finally:\n            return source()\n    finally:\n        return ''\nsink(f())\n")
add('control','nested_finally_outer_source_pos',1,"def f():\n    try:\n        try:\n            return source()\n        finally:\n            return ''\n    finally:\n        return source()\nsink(f())\n")
add('control','finally_break_assignment_pos',1,"def f():\n    x = ''\n    while True:\n        try:\n            break\n        finally:\n            x = source()\n    sink(x)\nf()\n")
add('control','finally_break_clean_override_neg',0,"def f():\n    x = source()\n    while True:\n        try:\n            break\n        finally:\n            x = ''\n    sink(x)\nf()\n")
add('control','finally_continue_assignment_pos',1,"def f():\n    x = ''\n    for _ in range(1):\n        try:\n            continue\n        finally:\n            x = source()\n    sink(x)\nf()\n")
add('control','finally_continue_clean_override_neg',0,"def f():\n    x = source()\n    for _ in range(1):\n        try:\n            continue\n        finally:\n            x = ''\n    sink(x)\nf()\n")
add('control','finally_return_overrides_break_neg',0,"def f():\n    while True:\n        try:\n            break\n        finally:\n            return\n    sink(source())\nf()\n")
add('control','return_inside_with_neg',0,"def f(manager):\n    with manager:\n        return\n    sink(source())\nf(object())\n")
add('control','return_inside_with_pos',1,"def f(manager):\n    with manager:\n        return source()\nsink(f(object()))\n")
add('control','while_true_break_skips_else_neg',0,"def f():\n    while True:\n        break\n    else:\n        sink(source())\nf()\n")
add('control','re_raise_preserves_exception_pos',1,"class Problem(Exception):\n    pass\ndef f():\n    try:\n        try:\n            raise Problem(source())\n        except Problem:\n            raise\n    except Problem as error:\n        sink(str(error))\nf()\n")
add('control','exception_explicit_cause_pos',1,"class Problem(Exception):\n    pass\ndef f():\n    try:\n        raise ValueError() from Problem(source())\n    except ValueError as error:\n        sink(error.__cause__)\nf()\n")
add('control','exception_new_payload_with_cause_pos',1,"class Problem(Exception):\n    pass\ndef f():\n    try:\n        raise ValueError(source()) from Problem()\n    except ValueError as error:\n        sink(str(error))\nf()\n")
add('control','raise_from_finally_to_outer_handler_pos',1,"class Problem(Exception):\n    pass\ndef f():\n    try:\n        try:\n            pass\n        finally:\n            raise Problem(source())\n    except Problem as error:\n        sink(str(error))\nf()\n")
add('control','loop_needs_three_passes_pos',1,"def f():\n    a = source()\n    b = c = ''\n    for _ in range(3):\n        c = b\n        b = a\n    sink(c)\nf()\n")
add('control','loop_needs_four_passes_pos',1,"def f():\n    a = source()\n    b = c = d = ''\n    for _ in range(4):\n        d = c\n        c = b\n        b = a\n    sink(d)\nf()\n")
add('control','finally_alias_write_pos',1,"def f():\n    a = ['']\n    b = a\n    try:\n        pass\n    finally:\n        b[0] = source()\n    sink(a[0])\nf()\n")

# Must-alias combinations.
add('alias','three_names_write_pos',1,"def f():\n    a = ['']\n    b = a\n    c = b\n    c[0] = source()\n    sink(a[0])\nf()\n")
add('alias','three_names_middle_rebind_neg',0,"def f():\n    a = ['']\n    b = a\n    c = b\n    b = [source()]\n    sink(c[0])\nf()\n")
add('alias','three_names_root_rebind_pos',1,"def f():\n    a = [source()]\n    b = a\n    c = b\n    a = ['']\n    sink(c[0])\nf()\n")
add('alias','diverging_branch_write_pos',1,"def f(flag):\n    a = ['']\n    if flag:\n        b = a\n    else:\n        b = ['']\n    b[0] = source()\n    sink(a[0])\nf(True)\n")
add('alias','loop_created_alias_write_pos',1,"def f():\n    a = ['']\n    b = ['']\n    for _ in range(1):\n        b = a\n    b[0] = source()\n    sink(a[0])\nf()\n")
add('alias','same_alias_both_branches_pos',1,"def f(flag):\n    a = ['']\n    if flag:\n        b = a\n    else:\n        b = a\n    b[0] = source()\n    sink(a[0])\nf(True)\n")
add('alias','delete_original_keeps_alias_pos',1,"def f():\n    a = [source()]\n    b = a\n    del a\n    sink(b[0])\nf()\n")
add('alias','delete_alias_then_rebind_neg',0,"def f():\n    a = ['']\n    b = a\n    del b\n    b = [source()]\n    sink(a[0])\nf()\n")
add('alias','delete_original_then_mutate_alias_pos',1,"def f():\n    a = ['']\n    b = a\n    del a\n    b[0] = source()\n    sink(b[0])\nf()\n")
add('alias','callee_rebinds_parameter_neg',0,"def mutate(items):\n    items = ['']\n    items[0] = source()\ndef f():\n    a = ['']\n    b = a\n    mutate(b)\n    sink(a[0])\nf()\n")
add('alias','callee_rebind_preserves_original_pos',1,"def mutate(items):\n    items = ['']\n    items[0] = ''\ndef f():\n    a = [source()]\n    b = a\n    mutate(b)\n    sink(a[0])\nf()\n")
add('alias','callee_mutates_without_rebind_pos',1,"def mutate(items):\n    items[0] = source()\ndef f():\n    a = ['']\n    b = a\n    mutate(b)\n    sink(a[0])\nf()\n")
add('alias','nonlocal_rhs_alias_pos',1,"def outer():\n    a = ['']\n    def inner():\n        nonlocal a\n        b = a\n        b[0] = source()\n    inner()\n    sink(a[0])\nouter()\n")
add('alias','nonlocal_alias_write_pos',1,"def outer():\n    a = ['']\n    b = a\n    def inner():\n        nonlocal b\n        b[0] = source()\n    inner()\n    sink(a[0])\nouter()\n")
add('alias','finally_break_alias_write_pos',1,"def f():\n    a = ['']\n    b = a\n    while True:\n        try:\n            break\n        finally:\n            b[0] = source()\n    sink(a[0])\nf()\n")

# Closure binding and defaults.
add('closure','def_late_binding_pos',1,"def f():\n    x = ''\n    def g():\n        return x\n    x = source()\n    sink(g())\nf()\n")
add('closure','def_late_clean_neg',0,"def f():\n    x = source()\n    def g():\n        return x\n    x = ''\n    sink(g())\nf()\n")
add('closure','loop_closure_after_pos',1,"def f():\n    x = ''\n    g = lambda: x\n    for x in [source()]:\n        pass\n    sink(g())\nf()\n")
add('closure','loop_closure_clean_after_break_neg',0,"def f():\n    x = source()\n    g = lambda: x\n    while True:\n        x = ''\n        break\n    sink(g())\nf()\n")
add('closure','higher_order_same_frame_pos',1,"def apply(fn):\n    return fn()\ndef f():\n    x = ''\n    g = lambda: x\n    x = source()\n    sink(apply(g))\nf()\n")
add('closure','higher_order_same_frame_clean_neg',0,"def apply(fn):\n    return fn()\ndef f():\n    x = source()\n    g = lambda: x\n    x = ''\n    sink(apply(g))\nf()\n")
add('closure','returned_snapshot_pos',1,"def outer():\n    x = source()\n    return lambda: x\nsink(outer()())\n")
add('closure','returned_snapshot_clean_neg',0,"def outer():\n    x = source()\n    g = lambda: x\n    x = ''\n    return g\nsink(outer()())\n")
add('closure','lambda_default_definition_time_pos',1,"def f():\n    x = source()\n    g = lambda value=x: value\n    x = ''\n    sink(g())\nf()\n")
add('closure','def_default_definition_time_pos',1,"def f():\n    x = source()\n    def g(value=x):\n        return value\n    x = ''\n    sink(g())\nf()\n")

# Coroutine and async-generator modeling.
add('async','awaited_direct_pos',1,"async def fetch():\n    return source()\nasync def f():\n    sink(await fetch())\n")
add('async','unawaited_internal_sink_neg',0,"async def fetch(value):\n    sink(value)\nfetch(source())\n")
add('async','awaited_internal_sink_pos',1,"async def fetch(value):\n    sink(value)\nasync def f():\n    await fetch(source())\n")
add('async','unawaited_mutation_neg',0,"async def mutate(items):\n    items[0] = source()\ndef f():\n    items = ['']\n    mutate(items)\n    sink(items[0])\nf()\n")
add('async','known_helper_awaits_pos',1,"async def fetch():\n    return source()\nasync def awaiter(coro):\n    return await coro\nasync def f():\n    sink(await awaiter(fetch()))\n")
add('async','known_helper_ignores_neg',0,"async def fetch():\n    return source()\nasync def ignore(coro):\n    return ''\nasync def f():\n    sink(await ignore(fetch()))\n")
add('async','known_helper_returns_coroutine_neg',0,"async def fetch():\n    return source()\nasync def identity(coro):\n    return coro\nasync def f():\n    sink(await identity(fetch()))\n")
add('async','known_helper_double_await_pos',1,"async def fetch():\n    return source()\nasync def identity(coro):\n    return coro\nasync def f():\n    sink(await await identity(fetch()))\n")
add('async','awaited_callable_result_pos',1,"async def make():\n    return lambda: source()\nasync def f():\n    fn = await make()\n    sink(fn())\n")
add('async','awaited_typed_result_pos',1,"class Box:\n    value = ''\nasync def make():\n    return Box()\nasync def f():\n    Box.value = source()\n    box = await make()\n    sink(box.value)\n")
add('async','async_generator_unconsumed_neg',0,"async def values():\n    yield source()\nsink(values())\n")
add('async','async_generator_iteration_pos',1,"async def values():\n    yield source()\nasync def f():\n    async for value in values():\n        sink(value)\n")
add('async','unknown_gather_awaited_pos',1,"async def fetch():\n    return source()\nasync def f():\n    sink(await asyncio.gather(fetch()))\n")
add('async','unknown_gather_unawaited_neg',0,"async def fetch():\n    return source()\nsink(asyncio.gather(fetch()))\n")
add('async','unknown_create_task_awaited_pos',1,"async def fetch():\n    return source()\nasync def f():\n    sink(await asyncio.create_task(fetch()))\n")
add('async','async_with_exit_sink_pos',1,"class Manager:\n    async def __aenter__(self):\n        return self\n    async def __aexit__(self, *args):\n        sink(source())\nasync def f():\n    async with Manager():\n        pass\n")

# Splat and keyword-pack routing.
add('ports','splat_into_method_pos',1,"class Consumer:\n    def take(self, value):\n        sink(value)\ndef forward(*args):\n    Consumer().take(*args)\nforward(source())\n")
add('ports','unknown_splat_before_trailing_pos',1,"def check(first, second):\n    sink(second)\ndef forward(*args):\n    check(*args, '')\nforward(source(), source())\n")
add('ports','known_splat_before_trailing_neg',0,"def check(first, second):\n    sink(second)\nargs = [source()]\ncheck(*args, '')\n")
add('ports','kwargs_forward_to_named_pos',1,"def consume(value):\n    sink(value)\ndef forward(**kwargs):\n    consume(**kwargs)\nforward(value=source())\n")
add('ports','kwargs_merge_with_explicit_pos',1,"def consume(value, other):\n    sink(value)\ndef forward(**kwargs):\n    consume(**kwargs, other='')\nforward(value=source())\n")
add('ports','kwargs_into_method_pos',1,"class Consumer:\n    def take(self, value):\n        sink(value)\ndef forward(**kwargs):\n    Consumer().take(**kwargs)\nforward(value=source())\n")
add('ports','two_splats_second_tainted_pos',1,"def consume(first, second):\n    sink(second)\nleft = ['']\nright = [source()]\nconsume(*left, *right)\n")
add('ports','two_dsplats_second_tainted_pos',1,"def consume(first, second):\n    sink(second)\nleft = {'first': ''}\nright = {'second': source()}\nconsume(**left, **right)\n")
add('ports','splat_self_receiver_clean_neg',0,"class Consumer:\n    def take(self, value):\n        sink(self)\nargs = [source()]\nConsumer().take(*args)\n")
add('ports','kwargs_return_then_read_pos',1,"def collect(**kwargs):\n    return kwargs\ndef f():\n    values = collect(value=source())\n    sink(values['value'])\nf()\n")

# Class attribute MRO/shadowing.
add('class','instance_attribute_shadows_tainted_class_neg',0,"class Box:\n    value = ''\ndef f():\n    Box.value = source()\n    box = Box()\n    box.value = ''\n    sink(box.value)\nf()\n")
add('class','subclass_attribute_shadows_base_neg',0,"class Base:\n    value = ''\nclass Child(Base):\n    value = ''\ndef f():\n    Base.value = source()\n    Child.value = ''\n    sink(Child().value)\nf()\n")
add('class','subclass_reads_tainted_base_pos',1,"class Base:\n    value = ''\nclass Child(Base):\n    pass\ndef f():\n    Base.value = source()\n    sink(Child().value)\nf()\n")
add('class','instance_attribute_shadows_clean_class_pos',1,"class Box:\n    value = ''\ndef f():\n    box = Box()\n    box.value = source()\n    sink(box.value)\nf()\n")
add('class','delete_instance_reveals_class_pos',1,"class Box:\n    value = ''\ndef f():\n    Box.value = source()\n    box = Box()\n    box.value = ''\n    del box.value\n    sink(box.value)\nf()\n")
add('class','instance_write_does_not_write_class_neg',0,"class Box:\n    value = ''\ndef f():\n    box = Box()\n    box.value = source()\n    sink(Box.value)\nf()\n")

# Ordered containers and repetition.
add('container','repeat_multiplier_not_element_neg',0,"def f():\n    xs = ['']\n    count = source()\n    xs *= count\n    sink(xs[0])\nf()\n")
add('container','repeat_then_overwrite_every_index_neg',0,"def f():\n    xs = [source()]\n    xs *= 2\n    xs[0] = ''\n    xs[1] = ''\n    sink(xs[0])\nf()\n")
add('container','empty_splat_then_overwrite_neg',0,"def f():\n    left = []\n    right = [*left, source()]\n    right[0] = ''\n    sink(right[0])\nf()\n")
add('container','empty_splat_then_source_pos',1,"def f():\n    left = []\n    right = [*left, source()]\n    sink(right[0])\nf()\n")
add('container','offset_splat_copy_pos',1,"def f():\n    left = [source(), '']\n    right = ['', *left]\n    sink(right[1])\nf()\n")
add('container','offset_splat_overwrite_neg',0,"def f():\n    left = [source(), '']\n    right = ['', *left]\n    right[1] = ''\n    sink(right[1])\nf()\n")
add('container','repeat_nested_element_pos',1,"def f():\n    xs = [[source()]]\n    xs *= 2\n    sink(xs[1][0])\nf()\n")
add('container','dict_repeated_literal_override_neg',0,"def f():\n    left = {'x': ''}\n    right = {**left, 'x': source(), 'x': ''}\n    sink(right['x'])\nf()\n")
add('container','dict_override_clears_nested_neg',0,"def f():\n    left = {'x': {'deep': source()}}\n    right = {**left, 'x': {}}\n    sink(right['x']['deep'])\nf()\n")

# Comprehension assignment expressions.
add('walrus','nested_comprehension_walrus_pos',1,"def f():\n    values = [[(y := source()) for _ in range(1)] for _ in range(1)]\n    sink(y)\nf()\n")
add('walrus','comprehension_filter_walrus_pos',1,"def f(items):\n    values = [item for item in items if (y := source())]\n    sink(y)\nf([1])\n")
add('walrus','walrus_rebinds_alias_neg',0,"def f():\n    a = ['']\n    y = a\n    values = [(y := ['']) for _ in range(1)]\n    y[0] = source()\n    sink(a[0])\nf()\n")
add('walrus','walrus_then_closure_pos',1,"def f():\n    x = ''\n    values = [(x := source()) for _ in range(1)]\n    g = lambda: x\n    sink(g())\nf()\n")
add('walrus','walrus_enclosing_function_scope_pos',1,"def source_in_comp():\n    values = [(x := source()) for _ in range(1)]\n    return x\ndef clean_in_comp():\n    values = [(x := '') for _ in range(1)]\n    return x\nsink(source_in_comp())\nsink(clean_in_comp())\n")
add('walrus','dict_comprehension_value_walrus_pos',1,"def f(items):\n    values = {item: (y := source()) for item in items}\n    sink(y)\nf([1])\n")

# Additional global/nonlocal and async-helper combinations.
add('alias','global_rhs_alias_mutation_pos',1,"a = ['']\ndef f():\n    global a\n    b = a\n    b[0] = source()\nf()\nsink(a[0])\n")
add('alias','global_alias_mutation_pos',1,"a = ['']\nb = a\ndef f():\n    global b\n    b[0] = source()\nf()\nsink(a[0])\n")
add('alias','global_alias_rebind_neg',0,"a = ['']\nb = a\ndef f():\n    global b\n    b = [source()]\nf()\nsink(a[0])\n")
add('alias','nonlocal_alias_rebind_neg',0,"def outer():\n    a = ['']\n    b = a\n    def inner():\n        nonlocal b\n        b = [source()]\n    inner()\n    sink(a[0])\nouter()\n")
add('async','unknown_function_awaited_pos',1,"async def fetch():\n    return source()\nasync def f():\n    sink(await unknown(fetch()))\n")
add('async','async_with_exit_mutation_pos',1,"class Manager:\n    value = ''\n    async def __aenter__(self):\n        return self\n    async def __aexit__(self, *args):\n        self.value = source()\nasync def f():\n    manager = Manager()\n    async with manager:\n        pass\n    sink(manager.value)\n")
add('closure','loop_higher_order_closure_pos',1,"def apply(fn):\n    return fn()\ndef f():\n    for x in [source()]:\n        g = lambda: x\n        sink(apply(g))\nf()\n")
# Caps that are not covered by the new Rust tests.
params=', '.join(f'a{i}' for i in range(17))
args=', '.join("source()" if i==16 else "''" for i in range(17))
add('caps','thread_args_seventeenth_pos',1,f"def target({params}):\n    sink(a16)\nthread = Thread(target=target, args=({args}))\n")
fields='\n'.join(f'    a{i}: str' for i in range(17))
add('caps','namedtuple_seventeenth_index_pos',1,f"from typing import NamedTuple\nclass Row(NamedTuple):\n{fields}\nrow = Row({args})\nsink(row[16])\n")
add('caps','five_annotation_types_are_counted',1,"class A: pass\nclass B: pass\nclass C: pass\nclass D: pass\nclass E: pass\ndef f(value: A | B | C | D | E):\n    sink(source())\nf(A())\n",caps=['types'])
add('caps','fifth_unknown_callback_is_counted',1,"def f0(): return ''\ndef f1(): return ''\ndef f2(): return ''\ndef f3(): return ''\ndef f4(): return source()\ndef f():\n    unknown(f0, f1, f2, f3, f4)\n    sink(source())\nf()\n",caps=['callables'])

results=[]
for i,c in enumerate(cases):
    path=OUT/'probes'/f"{c['group']}_{c['name']}.py"
    path.write_text(STUB+c['body'])
    cmd=[BIN,str(path),'--lang','python','--jobs','1','--taint-source',r'(^|\.)source$@return','--taint-sink','sink$@#0','--taint-format','json','--no-graph','-q']
    start=time.perf_counter()
    try:
        p=subprocess.run(cmd,capture_output=True,text=True,timeout=20)
        elapsed=time.perf_counter()-start
        doc=json.loads(p.stdout) if p.returncode==0 else None
    except Exception as e:
        results.append({**c,'error':repr(e)}); print('ERROR',c['name'],repr(e),flush=True); continue
    if doc is None:
        results.append({**c,'error':p.stderr,'returncode':p.returncode}); print('ERROR',c['name'],p.returncode,p.stderr[:200],flush=True); continue
    (OUT/'results'/f"{c['group']}_{c['name']}.json").write_text(json.dumps(doc,indent=2))
    hits=len(doc['findings']); observed_caps=[x['cap'] for x in doc['stats']['truncations']]
    ok=(hits>0)==bool(c['want']) and all(x in observed_caps for x in c['caps'])
    row={k:v for k,v in c.items() if k!='body'}
    row.update(hits=hits,complete=doc['stats']['complete'],caps=observed_caps,seconds=round(elapsed,4),ok=ok,limitation0=doc['limitations'][0])
    results.append(row)
    print(f"{'ok' if ok else 'FAIL'} {c['group']}/{c['name']}: want {'P' if c['want'] else 'N'}, got {hits}; complete={doc['stats']['complete']}; caps={observed_caps}",flush=True)
(OUT/'probe2-results.json').write_text(json.dumps(results,indent=2))
print(f"TOTAL {sum(x.get('ok',False) for x in results)}/{len(results)} as expected",flush=True)
