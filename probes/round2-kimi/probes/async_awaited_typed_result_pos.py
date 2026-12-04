def source():
    return input()

def sink(value):
    pass

class Box:
    value = ''
async def make():
    return Box()
async def f():
    Box.value = source()
    box = await make()
    sink(box.value)
