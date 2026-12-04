def source(): return '__ASTRA_TAINT__'
def sink(x): pass

async def get(*, x): return x
def make(v): return get(x=v)
async def entry(flag): sink(await make(source()))
