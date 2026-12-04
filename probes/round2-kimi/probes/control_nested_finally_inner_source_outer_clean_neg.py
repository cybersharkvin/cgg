def source():
    return input()

def sink(value):
    pass

def f():
    try:
        try:
            return ''
        finally:
            return source()
    finally:
        return ''
sink(f())
