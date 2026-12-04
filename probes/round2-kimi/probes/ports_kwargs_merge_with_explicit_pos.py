def source():
    return input()

def sink(value):
    pass

def consume(value, other):
    sink(value)
def forward(**kwargs):
    consume(**kwargs, other='')
forward(value=source())
