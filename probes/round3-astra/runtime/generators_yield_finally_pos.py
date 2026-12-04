def source(): return '__ASTRA_TAINT__'
def sink(x): pass

def values(x):
    try: yield x
    finally: pass
def entry(flag):
    for x in values(source()): sink(x)
