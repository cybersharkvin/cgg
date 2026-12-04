def source():
    return input()

def sink(value):
    pass

async def fetch():
    return source()
async def ignore(coro):
    return ''
async def f():
    sink(await ignore(fetch()))
