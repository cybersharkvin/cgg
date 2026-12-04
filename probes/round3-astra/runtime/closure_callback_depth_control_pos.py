def source(): return '__ASTRA_TAINT__'
def sink(x): pass

def make():
    x = source()
    def one():
        def two(): return list(map(lambda _: x, [0]))
        return two()
    return one()

def entry(flag): sink(make())
