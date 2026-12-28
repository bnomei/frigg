# The part of the standard library through which the types of a project pass, in our own words.

class ABCMeta(type):
    def register(cls, subclass): return subclass

class ABC(metaclass=ABCMeta): ...

def abstractmethod(function): return function
def get_cache_token() -> object: ...
