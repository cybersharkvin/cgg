
def source():
    return input()
def sink(x):
    pass
def clean(x):
    return str(x)
def identity(x):
    return x

from dataclasses import dataclass
@dataclass
class Box:
    value: str
    other: str
def main():
    box = Box(source(), "")
    sink(box.other)
