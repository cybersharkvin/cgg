import asyncio

def source():
    return input()

def sink(v):
    pass

def outer():
    x = source()
    def a():
        def b():
            def c():
                return list(map(lambda _: x, [0]))
            return c()
        return b()
    return a()

def main():
    sink(outer())
