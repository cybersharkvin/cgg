def source(): return 'x'
def sink(x): pass
def clean(x):
    sink(x)
    return x
def main():
    sink(clean(source()))
main()
