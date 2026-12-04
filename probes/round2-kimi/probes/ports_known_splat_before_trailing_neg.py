def source():
    return input()

def sink(value):
    pass

def check(first, second):
    sink(second)
args = [source()]
check(*args, '')
