def source():
    return input()

def sink(value):
    pass

async def fetch():
    return source()
async def identity(coro):
    return coro
async def f():
    sink(await await identity(fetch()))
