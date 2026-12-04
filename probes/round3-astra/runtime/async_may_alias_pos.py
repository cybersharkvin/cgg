def source(): return '__ASTRA_TAINT__'
def sink(x): pass

async def put(x, v): x[0] = v
async def entry(flag):
    a = ['']; b = ['']; c = a
    if flag: c = b
    await put(c, source())
    sink(a[0]); sink(b[0])
