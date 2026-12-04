def source():
    return input()

def sink(value):
    pass

async def values():
    yield source()
async def f():
    async for value in values():
        sink(value)
