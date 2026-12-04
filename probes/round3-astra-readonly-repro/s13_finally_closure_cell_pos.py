import asyncio

def source():
    return input()

def sink(v):
    pass

def make():
    x = ""
    try:
        return lambda: x
    finally:
        x = source()

def main():
    g = make()
    sink(g())
