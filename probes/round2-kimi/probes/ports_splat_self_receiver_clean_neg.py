def source():
    return input()

def sink(value):
    pass

class Consumer:
    def take(self, value):
        sink(self)
args = [source()]
Consumer().take(*args)
