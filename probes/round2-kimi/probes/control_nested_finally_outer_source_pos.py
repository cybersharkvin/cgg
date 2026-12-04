def source():
    return input()

def sink(value):
    pass

def f():
    try:
        try:
            return source()
        finally:
            return ''
    finally:
        return source()
sink(f())
