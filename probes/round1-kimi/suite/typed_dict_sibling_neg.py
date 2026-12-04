
def source():
    return input()
def sink(x):
    pass
def clean(x):
    return str(x)
def identity(x):
    return x

from typing import TypedDict
class Box(TypedDict):
    value: str
    other: str
def main():
    box = Box(value=source(), other="")
    sink(box["other"])
