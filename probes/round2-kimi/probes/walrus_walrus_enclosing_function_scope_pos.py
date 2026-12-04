def source():
    return input()

def sink(value):
    pass

def source_in_comp():
    values = [(x := source()) for _ in range(1)]
    return x
def clean_in_comp():
    values = [(x := '') for _ in range(1)]
    return x
sink(source_in_comp())
sink(clean_in_comp())
