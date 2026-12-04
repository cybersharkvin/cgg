def source():
    return input()

def sink(value):
    pass

class Manager:
    async def __aenter__(self):
        return self
    async def __aexit__(self, *args):
        sink(source())
async def f():
    async with Manager():
        pass
