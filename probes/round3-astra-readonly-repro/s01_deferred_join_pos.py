def source():
    return input()

def sink(v):
    pass

async def identity(x):
    return x

async def f(flag):
    c = identity("")
    if flag:
        c = identity(source())
    sink(await c)
