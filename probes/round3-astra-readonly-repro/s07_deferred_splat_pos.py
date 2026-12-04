def source():
    return input()

def sink(v):
    pass

async def check(a, b, *rest):
    return b

async def forward(*args):
    return await check(*args, "")

async def f():
    sink(await forward(source(), source()))
