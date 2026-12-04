def source(): return '__ASTRA_TAINT__'
def sink(x): pass

x = ''
def set_value(v):
    global x
    x = v
def entry(flag):
    set_value(source())
    sink(x)
