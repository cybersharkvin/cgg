import asyncio

def source():
    return input()

def sink(v):
    pass

def make(x):
    def get(v=x):
        return v
    return get

def main():
    g = make(source())
    sink(g())
