def source():
    return input()

def sink(value):
    pass

async def fetch():
    return source()
async def f():
    sink(await asyncio.gather(fetch()))
