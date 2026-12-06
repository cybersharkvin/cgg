def target():
    mid()
    return 1


def mid():
    target()


def other():
    target()


def top(obj):
    mid()
    obj.mid()
    return target


def selfy():
    selfy()
