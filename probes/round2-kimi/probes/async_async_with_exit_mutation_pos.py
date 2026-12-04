def source():
    return input()

def sink(value):
    pass

class Manager:
    value = ''
    async def __aenter__(self):
        return self
    async def __aexit__(self, *args):
        self.value = source()
async def f():
    manager = Manager()
    async with manager:
        pass
    sink(manager.value)
