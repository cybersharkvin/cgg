def source():
    return input()

def sink(v):
    pass

class M:
    def __init__(self):
        self.value = ""
    def __enter__(self):
        return self
    def __exit__(self, *a):
        self.value = source()

def f():
    m = M()
    while True:
        with m:
            break
    sink(m.value)
