def source(): return '__ASTRA_TAINT__'
def sink(x): pass

def child():
    yield source()
    return ''
def parent():
    value = yield from child()
    sink(value)
def entry(flag): list(parent())
