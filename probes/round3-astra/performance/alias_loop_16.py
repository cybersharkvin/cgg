def source(): return 'tainted'
def sink(x): pass
def entry(flag):
    a0 = ['']
    a1 = ['']
    a2 = ['']
    a3 = ['']
    a4 = ['']
    a5 = ['']
    a6 = ['']
    a7 = ['']
    a8 = ['']
    a9 = ['']
    a10 = ['']
    a11 = ['']
    a12 = ['']
    a13 = ['']
    a14 = ['']
    a15 = ['']
    for iteration in range(2):
        b0 = a0
        if flag: b0 = a1
        b1 = a1
        if flag: b1 = a2
        b2 = a2
        if flag: b2 = a3
        b3 = a3
        if flag: b3 = a4
        b4 = a4
        if flag: b4 = a5
        b5 = a5
        if flag: b5 = a6
        b6 = a6
        if flag: b6 = a7
        b7 = a7
        if flag: b7 = a8
        b8 = a8
        if flag: b8 = a9
        b9 = a9
        if flag: b9 = a10
        b10 = a10
        if flag: b10 = a11
        b11 = a11
        if flag: b11 = a12
        b12 = a12
        if flag: b12 = a13
        b13 = a13
        if flag: b13 = a14
        b14 = a14
        if flag: b14 = a15
        b15 = a15
        if flag: b15 = a0
        b0[0] = source()
    sink(a0[0])
