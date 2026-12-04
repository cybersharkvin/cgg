def source():
    return input()

def sink(v):
    pass

async def identity(x):
    return x

def make(v):
    return identity(x=v)

async def f():
    sink(await make(source()))
