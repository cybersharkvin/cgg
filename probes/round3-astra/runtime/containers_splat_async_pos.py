def source(): return '__ASTRA_TAINT__'
def sink(x): pass

async def get(first, second, *rest): return second
async def forward(*args): return await get(*args, '')
async def entry(flag): sink(await forward(source(), source()))
