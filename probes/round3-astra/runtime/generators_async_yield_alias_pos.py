def source(): return '__ASTRA_TAINT__'
def sink(x): pass

async def values(a): yield a[0]
async def entry(flag):
    a = ['']; g = values(a)
    a[0] = source()
    async for x in g: sink(x)
