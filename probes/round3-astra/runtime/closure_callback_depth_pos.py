def source(): return '__ASTRA_TAINT__'
def sink(x): pass

def make():
    x = source()
    def one():
        def two():
            def three(): return list(map(lambda _: x, [0]))
            return three()
        return two()
    return one()
def entry(flag): sink(make())
