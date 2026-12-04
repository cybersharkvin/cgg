def source(): return '__ASTRA_TAINT__'
def sink(x): pass

class Problem(Exception): pass
def entry(flag):
    a = ['']; b = a
    try:
        try: raise Problem('')
        except Problem: b[0] = source()
        finally: a = ['']
    finally: sink(b[0])
