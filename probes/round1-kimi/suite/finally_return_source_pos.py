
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
        return ""
    finally:
        return source()
def main():
    sink(helper())
