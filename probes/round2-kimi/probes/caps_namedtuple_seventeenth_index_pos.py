def source():
    return input()

def sink(value):
    pass

from typing import NamedTuple
class Row(NamedTuple):
    a0: str
    a1: str
    a2: str
    a3: str
    a4: str
    a5: str
    a6: str
    a7: str
    a8: str
    a9: str
    a10: str
    a11: str
    a12: str
    a13: str
    a14: str
    a15: str
    a16: str
row = Row('', '', '', '', '', '', '', '', '', '', '', '', '', '', '', '', source())
sink(row[16])
