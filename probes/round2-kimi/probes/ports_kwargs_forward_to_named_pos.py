def source():
    return input()

def sink(value):
    pass

def consume(value):
    sink(value)
def forward(**kwargs):
    consume(**kwargs)
forward(value=source())
