def source():
    return input()

def sink(value):
    pass

async def mutate(items):
    items[0] = source()
def f():
    items = ['']
    mutate(items)
    sink(items[0])
f()
