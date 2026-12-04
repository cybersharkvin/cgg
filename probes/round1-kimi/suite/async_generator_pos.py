
def source():
    return input()
def sink(x):
    pass
def clean(x):
    return str(x)
def identity(x):
    return x

async def agen():
    yield source()
async def main():
    async for x in agen():
        sink(x)
