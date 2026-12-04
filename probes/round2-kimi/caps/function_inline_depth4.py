def source():
    return input()

def sink(value):
    pass

def outer():
    x = source()
    def a():
        def b():
            def c():
                def d():
                    return x
                return d()
            return c()
        return b()
    return a()
sink(outer())
