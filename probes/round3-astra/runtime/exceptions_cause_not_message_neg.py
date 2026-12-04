def source(): return '__ASTRA_TAINT__'
def sink(x): pass

class Problem(Exception): pass
def entry(flag):
    try:
        try: raise Problem(source())
        except Problem as e: raise ValueError('') from e
    except ValueError as e: sink(str(e))
