def source():
    return input()

def sink(value):
    pass

def consume(first, second):
    sink(second)
left = ['']
right = [source()]
consume(*left, *right)
