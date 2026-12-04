def source(): return '__ASTRA_TAINT__'
def sink(x): pass

class Problem(Exception): pass
def entry(flag):
    try:
        try: raise Problem('')
        except Problem:
            try: raise ValueError(source())
            except ValueError: pass
            raise
    except Problem as e: sink(str(e))
