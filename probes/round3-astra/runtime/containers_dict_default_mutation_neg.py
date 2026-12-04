def source(): return '__ASTRA_TAINT__'
def sink(x): pass

def entry(flag):
    a = {'x': source()}
    def get(v=a): return v['x']
    a['x'] = ''
    sink(get())
