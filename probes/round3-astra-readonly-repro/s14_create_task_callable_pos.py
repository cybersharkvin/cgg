import asyncio

def source():
    return input()

def sink(v):
    pass

async def make():
    return lambda: source()

async def main():
    fn = await asyncio.create_task(make())
    sink(fn())
