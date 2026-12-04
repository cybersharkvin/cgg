def source(): return 'x'
def sink(x): pass
class Problem(Exception): pass
def main():
    try:
        raise Problem(source())
    except Problem as e:
        sink(str(e))
main()
