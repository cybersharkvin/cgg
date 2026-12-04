def source(): return '__ASTRA_TAINT__'
def sink(x): pass

class Box: pass
def entry(flag):
    Box.value = source()
    b = Box(); b.value = ''
    if flag: del b.value
    else: del b.value
    sink(b.value)
