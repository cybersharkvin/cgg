def source():
    return input()

def sink(v):
    pass

async def first(xs):
    return xs[0]

async def f():
    xs = [""]
    task = first(xs)
    xs[0] = source()
    sink(await task)
