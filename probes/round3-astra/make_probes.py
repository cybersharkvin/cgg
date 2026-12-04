#!/usr/bin/env python3
"""Fresh semantic interaction cases; oracle.py independently executes both branches."""
import json
from pathlib import Path
from textwrap import dedent
HERE = Path(__file__).resolve().parent
CASES = []
def case(group, name, body, reason):
    CASES.append((group, name, dedent(body).strip(), reason))
case('finally', 'alias_break', '''
def entry(flag):
    a = [C]; b = a
    while True:
        try: break
        finally: b[0] = T
    sink(a[0])
''', 'finally mutates the shared list before break resumes')
case('finally', 'alias_return', '''
def entry(flag):
    a = [C]; b = a
    def f():
        try: return b
        finally: a[0] = T
    sink(f()[0])
''', 'returned list retains identity and sees finally mutation')
case('finally', 'return_value_frozen', '''
def entry(flag):
    x = T
    def f():
        nonlocal x
        try: return x
        finally: x = C
    sink(f())
''', 'return expression evaluated before finally rebinding')
case('finally', 'nested_continue', '''
def entry(flag):
    a = [C]; b = a
    for i in [0]:
        try:
            try: continue
            finally: b[0] = C
        finally: a[0] = T
    sink(b[0])
''', 'outer finally last assignment wins across continue')
case('finally', 'break_replaced_return', '''
def entry(flag):
    def f():
        while True:
            try: break
            finally: return T
        return C
    sink(f())
''', 'return in finally discards break and unreachable tail')
case('finally', 'conditional_finally_return', '''
def entry(flag):
    def f():
        try: return T
        finally:
            if flag: return T
    sink(f())
''', 'both pending and replacement return carry the same value')
case('finally', 'handler_finally_alias', '''
class Problem(Exception): pass
def entry(flag):
    a = [C]; b = a
    try:
        try: raise Problem('')
        except Problem: b[0] = T
        finally: a = ['']
    finally: sink(b[0])
''', 'root rebind must not erase surviving alias contents')
case('finally', 'loop_else_finally', '''
def entry(flag):
    x = C
    for i in [0]:
        try: continue
        finally: x = T
    else: sink(x)
''', 'continue still permits loop else after finalization')
case('async', 'finally_await_return', '''
async def value(x): return x
async def entry(flag):
    x = C
    try: pass
    finally: x = await value(T)
    sink(x)
''', 'await inside finally produces full return')
case('async', 'try_await_alias', '''
async def put(x, v): x[0] = v
async def entry(flag):
    a = [C]; b = a
    try: await put(b, T)
    finally: sink(a[0])
''', 'awaited mutation reaches alias read in finally')
case('async', 'await_break_finally', '''
async def value(x): return x
async def entry(flag):
    x = C
    while True:
        try: break
        finally: x = await value(T)
    sink(x)
''', 'break carries environment after await in finally')
case('async', 'return_closure', '''
async def make(x):
    def read(): return x
    return read
async def entry(flag):
    f = await make(T)
    sink(f())
''', 'await result callable carries closed-over argument')
case('async', 'may_alias', '''
async def put(x, v): x[0] = v
async def entry(flag):
    a = ['']; b = ['']; c = a
    if flag: c = b
    await put(c, T)
    sink(a[0]); sink(b[0])
''', 'awaited write reaches one target of may alias')
case('async', 'late_mutable_default', '''
async def entry(flag):
    a = [C]
    async def get(x=a): return x[0]
    a[0] = T
    sink(await get())
''', 'default binds object identity not immutable contents')
case('async', 'kw_factory', '''
async def get(*, x): return x
def make(v): return get(x=v)
async def entry(flag): sink(await make(T))
''', 'keyword deferred value crosses synchronous summary')
case('async', 'recursive_deferred', '''
async def recurse(n, x):
    if n: return await recurse(n-1, x)
    return x
async def entry(flag): sink(await recurse(2, T))
''', 'recursive coroutine forwarding retains argument')
case('closure', 'alias_live_cell', '''
def apply(f): return f()
def entry(flag):
    a = [C]; b = a
    def f(): return b[0]
    a[0] = T
    sink(apply(f))
''', 'higher-order closure sees alias mutation at call')
case('closure', 'mutate_after_handoff', '''
def apply(f, a, v):
    a[0] = v
    return f()
def entry(flag):
    a = [C]
    def f(): return a[0]
    sink(apply(f, a, T))
''', 'closure reads cell after higher-order callee mutates object')
case('closure', 'default_alias', '''
def entry(flag):
    a = [C]; b = a
    def f(x=b): return x[0]
    a[0] = T
    sink(f())
''', 'definition-time default retains mutable object identity')
case('closure', 'default_rebound', '''
def entry(flag):
    a = [T]
    def f(x=a): return x[0]
    a = [C]
    sink(f())
''', 'rebinding name does not replace default object')
case('closure', 'lambda_default_alias', '''
def entry(flag):
    a = [C]
    f = lambda x=a: x[0]
    a[0] = T
    sink(f())
''', 'lambda default object observes mutation')
case('closure', 'finally_late_cell', '''
def apply(f): return f()
def entry(flag):
    x = C
    def f(): return x
    try: pass
    finally: x = T
    sink(apply(f))
''', 'closure passed after finally sees post-finally cell')
case('closure', 'nonlocal_alias_rebind', '''
def entry(flag):
    a = [T]; b = a
    def f():
        nonlocal a
        a = [C]
    f()
    sink(b[0])
''', 'nonlocal root rebind preserves old object in alias')
case('alias', 'root_two_survivors', '''
def entry(flag):
    a = [C]; b = a; c = a
    a = ['']
    b[0] = T
    sink(c[0])
''', 'surviving aliases still share the old object')
case('alias', 'loop_join', '''
def entry(flag):
    a = ['']; b = ['']; c = a
    for i in [0]:
        if flag: c = b
        c[0] = T
    sink(a[0]); sink(b[0])
''', 'loop may-alias write reaches at least one list')
case('alias', 'join_then_detach', '''
def entry(flag):
    a = [T]; b = [T]; c = a
    if flag: c = b
    c = [C]
    sink(a[0]); sink(b[0])
''', 'may-alias root rebinding never mutates old targets')
case('alias', 'del_root_survivors', '''
def entry(flag):
    a = [C]; b = a; c = a
    del a
    b[0] = T
    sink(c[0])
''', 'deleting root leaves aliases sharing object')
case('alias', 'loop_fixed_identity', '''
def entry(flag):
    a = [C]; b = a
    for i in [0, 1]:
        a = ['']
        b[0] = T
    sink(b[0])
''', 'loop rebinding of old root does not change survivor')
case('exceptions', 'nested_handler_restore', '''
class Problem(Exception): pass
def entry(flag):
    try:
        try: raise Problem(T)
        except Problem:
            try: raise ValueError(C)
            except ValueError: pass
            raise
    except Problem as e: sink(str(e))
''', 'leaving inner handler restores outer active exception')
case('exceptions', 'finally_reraise', '''
class Problem(Exception): pass
def entry(flag):
    try:
        try: raise Problem(T)
        finally: raise
    except Problem as e: sink(str(e))
''', 'pending exception is active inside finally')
case('exceptions', 'suppress_context_flag', '''
class Problem(Exception): pass
def entry(flag):
    try:
        try: raise Problem(T)
        except Problem: raise ValueError('') from None
    except ValueError as e: sink(str(e.__context__))
''', 'from None hides display but retains __context__ object')
case('exceptions', 'cause_not_message', '''
class Problem(Exception): pass
def entry(flag):
    try:
        try: raise Problem(C)
        except Problem as e: raise ValueError(T) from e
    except ValueError as e: sink(str(e))
''', 'cause payload is not part of str(new exception)')
case('generators', 'yield_from', '''
def child(x): yield x
def parent(x): yield from child(x)
def entry(flag):
    for x in parent(T): sink(x)
''', 'yield-from delegates item values')
case('generators', 'yield_finally', '''
def values(x):
    try: yield x
    finally: pass
def entry(flag):
    for x in values(T): sink(x)
''', 'generator yield survives finally')
case('generators', 'send_result', '''
def values():
    x = yield ''
    yield x
def entry(flag):
    g = values(); next(g)
    sink(g.send(T))
''', 'send feeds suspended yield expression')
case('generators', 'async_yield_alias', '''
async def values(a): yield a[0]
async def entry(flag):
    a = [C]; g = values(a)
    a[0] = T
    async for x in g: sink(x)
''', 'async generator reads mutable argument when iterated')
case('state', 'class_same_function', '''
class Box: pass
def entry(flag):
    Box.value = T
    b = Box()
    sink(b.value)
''', 'class assignment visible to instance in same function')
case('state', 'class_cross_function', '''
class Box: value = ''
def set_value(x): Box.value = x
def entry(flag):
    set_value(T)
    sink(Box.value)
''', 'class writes cross functions; documented limitation')
case('state', 'global_cross_function', '''
x = ''
def set_value(v):
    global x
    x = v
def entry(flag):
    set_value(T)
    sink(x)
''', 'global writes cross functions; documented limitation')
case('state', 'delete_conditional_shadow', '''
class Box: pass
def entry(flag):
    Box.value = T
    b = Box(); b.value = C
    if flag: del b.value
    else: del b.value
    sink(b.value)
''', 'deleting instance attribute on both paths exposes class')
case('containers', 'repeat_shared_nested', '''
def entry(flag):
    a = [[C]] * 2
    a[0][0] = T
    sink(a[1][0])
''', 'list repetition duplicates references not nested objects')
case('containers', 'comprehension_alias', '''
def entry(flag):
    a = [C]; b = a
    [(b := [T]) for i in [0]]
    sink(b[0])
''', 'nonempty comprehension walrus rebinds alias')
case('containers', 'splat_async', '''
async def get(first, second, *rest): return second
async def forward(*args): return await get(*args, '')
async def entry(flag): sink(await forward(T, T))
''', 'valid arity async unknown splat must reach second parameter')
case('containers', 'dict_default_mutation', '''
def entry(flag):
    a = {'x': C}
    def get(v=a): return v['x']
    a['x'] = T
    sink(get())
''', 'dictionary default is same mutable object')
HEADER = "def source(): return '__ASTRA_TAINT__'\ndef sink(x): pass\n\n"
rows = []
(HERE / 'runtime').mkdir(parents=True, exist_ok=True)
for group, name, body, reason in CASES:
    for positive in (True, False):
        suffix = 'pos' if positive else 'neg'
        filename = f'{group}_{name}_{suffix}.py'
        # Token-aware substitution leaves class names and larger identifiers intact.
        import re
        text = re.sub(r'\b[TC]\b', lambda m: ('source()' if positive else "''") if m[0] == 'T' else ("''" if positive else 'source()'), body)
        (HERE / 'runtime' / filename).write_text(HEADER + text + '\n')
        rows.append({'name': filename[:-3], 'group': group, 'want': int(positive), 'reason': reason, 'file': 'runtime/' + filename})
(HERE / 'manifest.json').write_text(json.dumps(rows, indent=2) + '\n')
print(f'Created {len(rows)} probes across {len(set(r["group"] for r in rows))} categories')
