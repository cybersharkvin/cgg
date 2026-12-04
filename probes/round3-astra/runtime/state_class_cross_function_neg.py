def source(): return '__ASTRA_TAINT__'
def sink(x): pass

class Box: value = ''
def set_value(x): Box.value = x
def entry(flag):
    set_value('')
    sink(Box.value)
