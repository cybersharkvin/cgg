def source():
    return input()

def sink(value):
    pass

def check(first, second):
    sink(second)
def forward(*args):
    check(*args, '')
forward(source(), source())
