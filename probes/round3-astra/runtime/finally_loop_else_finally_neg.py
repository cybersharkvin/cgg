def source(): return '__ASTRA_TAINT__'
def sink(x): pass

def entry(flag):
    x = source()
    for i in [0]:
        try: continue
        finally: x = ''
    else: sink(x)
