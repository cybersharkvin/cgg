def source(): return '__ASTRA_TAINT__'
def sink(x): pass

import asyncio
class Box:
    def get(self): return source()
async def make(): return Box()
async def entry(flag):
    x = await asyncio.create_task(make())
    sink(x.get())
