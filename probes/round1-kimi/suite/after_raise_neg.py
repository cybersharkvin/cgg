def source(): return 'x'
def sink(x): pass
def main():
    raise ValueError()
    sink(source())
main()
