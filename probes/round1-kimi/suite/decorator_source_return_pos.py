
def source():
    return input()
def sink(x):
    pass
def clean(x):
    return str(x)
def identity(x):
    return x

def deco(f):
    def wrapper(*args, **kwargs):
        return source()
    return wrapper
@deco
def clean_function():
    return ""
def main():
    sink(clean_function())
