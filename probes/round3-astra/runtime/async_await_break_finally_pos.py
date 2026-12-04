def source(): return '__ASTRA_TAINT__'
def sink(x): pass

async def value(x): return x
async def entry(flag):
    x = ''
    while True:
        try: break
        finally: x = await value(source())
    sink(x)
