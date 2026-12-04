def source():
    return input()

def sink(value):
    pass

async def fetch():
    return source()
sink(asyncio.gather(fetch()))
