def source(): return 'tainted'
def sink(x): pass
async def f0(x): return x
async def f1(x): return await f0(x)
async def f2(x): return await f1(x)
async def f3(x): return await f2(x)
async def f4(x): return await f3(x)
async def f5(x): return await f4(x)
async def f6(x): return await f5(x)
async def f7(x): return await f6(x)
async def entry(): sink(await f7(source()))
