class Error(Exception): ...
error = Error

def copy(x): return x
def deepcopy(x, memo=None): return x
def replace(obj, /, **changes: object): return obj
