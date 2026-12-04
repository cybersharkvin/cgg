
def source():
    return input()
def sink(x):
    pass
def clean(x):
    return str(x)
def identity(x):
    return x

def helper():
    try:
        return source()
    finally:
        pass
def main():
    sink(helper())
