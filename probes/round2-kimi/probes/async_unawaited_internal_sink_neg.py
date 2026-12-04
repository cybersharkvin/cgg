def source():
    return input()

def sink(value):
    pass

async def fetch(value):
    sink(value)
fetch(source())
