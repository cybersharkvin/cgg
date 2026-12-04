
def source():
    return input()
def sink(x):
    pass
def clean(x):
    return str(x)
def identity(x):
    return x

from typing import NamedTuple
class Box(NamedTuple):
    value: str
    other: str
def main():
    box = Box(source(), "")
    sink(box.other)
