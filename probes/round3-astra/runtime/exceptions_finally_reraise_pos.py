def source(): return '__ASTRA_TAINT__'
def sink(x): pass

class Problem(Exception): pass
def entry(flag):
    try:
        try: raise Problem(source())
        finally: raise
    except Problem as e: sink(str(e))
