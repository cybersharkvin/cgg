def source(): return 'tainted'
def sink(x): pass
def apply(f): return f()
def entry():
    x = source()
    def f0(): return x
    sink(apply(f0))
    def f1(): return x
    sink(apply(f1))
    def f2(): return x
    sink(apply(f2))
    def f3(): return x
    sink(apply(f3))
    def f4(): return x
    sink(apply(f4))
    def f5(): return x
    sink(apply(f5))
    def f6(): return x
    sink(apply(f6))
    def f7(): return x
    sink(apply(f7))
    def f8(): return x
    sink(apply(f8))
    def f9(): return x
    sink(apply(f9))
    def f10(): return x
    sink(apply(f10))
    def f11(): return x
    sink(apply(f11))
    def f12(): return x
    sink(apply(f12))
    def f13(): return x
    sink(apply(f13))
    def f14(): return x
    sink(apply(f14))
    def f15(): return x
    sink(apply(f15))
