def source(): return 'x'
def sink(x): pass
def clean(x): return 0
def main():
    x = source()
    clean(x)
    sink(x)
main()
