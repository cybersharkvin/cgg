
def source():
    return input()
def sink(x):
    pass
def clean(x):
    return str(x)
def identity(x):
    return x

class Manager:
    async def __aenter__(self):
        return source()
    async def __aexit__(self, *args):
        pass
async def main():
    async with Manager() as x:
        sink(x)
