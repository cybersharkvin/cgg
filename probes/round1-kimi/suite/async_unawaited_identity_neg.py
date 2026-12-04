
def source():
    return input()
def sink(x):
    pass
def clean(x):
    return str(x)
def identity(x):
    return x

async def identity_async(x):
    return x
def main():
    sink(identity_async(source()))
