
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
    values = [x async for x in agen()]
    sink(values[0])
