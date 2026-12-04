def source(): return '__ASTRA_TAINT__'
def sink(x): pass

def entry(flag):
    a = ['']; b = a
    for i in [0]:
        try:
            try: continue
            finally: b[0] = ''
        finally: a[0] = source()
    sink(b[0])
