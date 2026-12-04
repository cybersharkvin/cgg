def source(): return '__ASTRA_TAINT__'
def sink(x): pass

class Problem(Exception): pass
def entry(flag):
    try:
        try: raise Problem('')
        except Problem as e: raise ValueError(source()) from e
    except ValueError as e: sink(str(e))
