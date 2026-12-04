def source():
    return input()

def sink(value):
    pass

class Consumer:
    def take(self, value):
        sink(value)
def forward(*args):
    Consumer().take(*args)
forward(source())
