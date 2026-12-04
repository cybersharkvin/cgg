
def source():
    return input()
def sink(x):
    pass
def clean(x):
    return str(x)
def identity(x):
    return x

class Box:
    def set(self, value):
        self.value = value
    def get(self):
        return self.value
def main():
    a = Box()
    b = a
    b.set(source())
    sink(a.get())
