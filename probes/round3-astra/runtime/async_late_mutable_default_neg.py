def source(): return '__ASTRA_TAINT__'
def sink(x): pass

async def entry(flag):
    a = [source()]
    async def get(x=a): return x[0]
    a[0] = ''
    sink(await get())
