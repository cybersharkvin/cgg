def source():
    return input()

def sink(value):
    pass

async def make():
    return lambda: source()
async def f():
    fn = await make()
    sink(fn())
