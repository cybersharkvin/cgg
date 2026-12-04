def source():
    return input()

def sink(v):
    pass

def outer():
    x = source()
    return list(map(lambda _: x, [0]))

def main():
    sink(outer())
