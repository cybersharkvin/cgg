def source():
    return input()

def sink(value):
    pass

async def values():
    yield source()
sink(values())
