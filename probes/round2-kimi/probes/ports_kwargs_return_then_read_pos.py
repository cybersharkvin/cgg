def source():
    return input()

def sink(value):
    pass

def collect(**kwargs):
    return kwargs
def f():
    values = collect(value=source())
    sink(values['value'])
f()
