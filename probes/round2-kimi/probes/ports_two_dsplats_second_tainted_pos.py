def source():
    return input()

def sink(value):
    pass

def consume(first, second):
    sink(second)
left = {'first': ''}
right = {'second': source()}
consume(**left, **right)
