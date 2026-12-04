def source(): return '__ASTRA_TAINT__'
def sink(x): pass

import asyncio
async def make(): return lambda: source()
async def entry(flag):
    f = await asyncio.create_task(make())
    sink(f())
