def source(): return '__ASTRA_TAINT__'
def sink(x): pass

async def put(x, v): x[0] = v
async def entry(flag):
    a = ['']; b = a
    try: await put(b, source())
    finally: sink(a[0])
