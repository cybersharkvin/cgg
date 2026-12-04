def source(): return '__ASTRA_TAINT__'
def sink(x): pass

async def recurse(n, x):
    if n: return await recurse(n-1, x)
    return x
async def entry(flag): sink(await recurse(2, source()))
