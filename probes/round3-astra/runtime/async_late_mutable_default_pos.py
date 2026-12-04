def source(): return '__ASTRA_TAINT__'
def sink(x): pass

async def entry(flag):
    a = ['']
    async def get(x=a): return x[0]
    a[0] = source()
    sink(await get())
