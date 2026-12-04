
def source():
    return input()
def sink(x):
    pass
def clean(x):
    return str(x)
def identity(x):
    return x

class Box:
    @property
    def value(self):
        return self._value
    @value.setter
    def value(self, new):
        self._value = new
def main():
    b = Box()
    b.value = source()
    sink(b.value)
