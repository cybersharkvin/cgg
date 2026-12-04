def source(): return '__ASTRA_TAINT__'
def sink(x): pass

async def put(x, v): x[0] = v
async def entry(flag):
    a = [source()]; b = a
    try: await put(b, '')
    finally: sink(a[0])
