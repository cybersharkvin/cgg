def source():
    return input()

def sink(value):
    pass

class Consumer:
    def take(self, value):
        sink(value)
def forward(**kwargs):
    Consumer().take(**kwargs)
forward(value=source())
