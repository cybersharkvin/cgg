def source():
    return input()

def sink(value):
    pass

async def fetch():
    return source()
async def awaiter(coro):
    return await coro
async def f():
    sink(await awaiter(fetch()))
