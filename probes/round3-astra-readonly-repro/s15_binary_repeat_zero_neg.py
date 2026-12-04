import asyncio

def source():
    return input()

def sink(v):
    pass

def main():
    sink([source()] * 0)
