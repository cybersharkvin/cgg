#!/usr/bin/env python3
import json
import re
from pathlib import Path
from textwrap import dedent
HERE=Path(__file__).resolve().parent
CASES=[
('finally','returned_closure', '''
def make():
    x = C
    try: return lambda: x
    finally: x = T
def entry(flag):
    g = make()
    sink(g())
''','finally changes a cell retained by the returned closure'),
('async','task_callable', '''
import asyncio
async def make(): return lambda: T
async def entry(flag):
    f = await asyncio.create_task(make())
    sink(f())
''','awaiting create_task returns a callable, not only its taint'),
('async','task_typed', '''
import asyncio
class Box:
    def get(self): return T
async def make(): return Box()
async def entry(flag):
    x = await asyncio.create_task(make())
    sink(x.get())
''','awaiting create_task preserves class identity for method dispatch'),
('closure','returned_default', '''
def make(x):
    def get(v=x): return v
    return get
def entry(flag):
    g = make(T)
    sink(g())
''','returned default is substituted from concrete caller argument'),
('closure','callback_depth', '''
def make():
    x = T
    def one():
        def two():
            def three(): return list(map(lambda _: x, [0]))
            return three()
        return two()
    return one()
def entry(flag): sink(make())
''','map callback inside third inline frame reads captured source'),
('closure','setter_after_capture', '''
def apply(setter, get):
    setter()
    return get()
def entry(flag):
    x = C
    def setter():
        nonlocal x
        x = T
    def get(): return x
    sink(apply(setter, get))
''','callbacks share the same nonlocal cell after caller snapshot'),
('generators','yield_from_return', '''
def child():
    yield C
    return T
def parent():
    value = yield from child()
    sink(value)
def entry(flag): list(parent())
''','yield-from expression evaluates to child return, not yielded elements'),
('alias','callee_survivor', '''
def put(a):
    b = a
    a = ['']
    b[0] = T
def entry(flag):
    a = [C]
    put(a)
    sink(a[0])
''','callee surviving alias retains identity of original argument'),
]
HEADER="def source(): return '__ASTRA_TAINT__'\ndef sink(x): pass\n\n"
rows=[]
for group,name,body,reason in CASES:
    for positive in (True,False):
        suffix='pos' if positive else 'neg'
        name2=f'{group}_{name}_{suffix}'
        body2=re.sub(r'\b[TC]\b',lambda m: ('source()' if positive else "''") if m[0]=='T' else ("''" if positive else 'source()'),dedent(body).strip())
        path=f'runtime/{name2}.py'
        (HERE/path).write_text(HEADER+body2+'\n')
        rows.append(dict(name=name2,group=group,want=int(positive),reason=reason,file=path))
for positive in (True,False):
    suffix='pos' if positive else 'neg'
    n=1 if positive else 0
    name=f'containers_ordinary_repeat_{suffix}'
    path=f'runtime/{name}.py'
    (HERE/path).write_text(HEADER+f'def entry(flag): sink([source()] * {n})\n')
    rows.append(dict(name=name,group='containers',want=int(positive),reason='zero repetition produces an empty list; count one preserves element',file=path))
    name=f'generators_body_deferred_{suffix}'
    path=f'runtime/{name}.py'
    body="def gen():\n    sink(source())\n    yield ''\ndef entry(flag):\n    g = gen()\n"
    body+='    list(g)\n' if positive else '    g.close()\n'
    (HERE/path).write_text(HEADER+body)
    rows.append(dict(name=name,group='generators',want=int(positive),reason='generator body executes only when advanced, not created/closed before first iteration',file=path))
(HERE/'followup.json').write_text(json.dumps(rows,indent=2)+'\n')
print('Created',len(rows),'follow-up probes')
