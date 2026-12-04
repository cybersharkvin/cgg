def source(): return '__ASTRA_TAINT__'
def sink(x): pass

def entry(flag):
    x = ''
    for i in [0]:
        try: continue
        finally: x = source()
    else: sink(x)
