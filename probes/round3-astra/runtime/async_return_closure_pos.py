def source(): return '__ASTRA_TAINT__'
def sink(x): pass

async def make(x):
    def read(): return x
    return read
async def entry(flag):
    f = await make(source())
    sink(f())
