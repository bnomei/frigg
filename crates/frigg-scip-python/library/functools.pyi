from typing import Any, Callable, Generic, Iterable, TypeVar

_T = TypeVar("_T")
_S = TypeVar("_S")
_F = TypeVar("_F")

WRAPPER_ASSIGNMENTS: tuple[str, ...]
WRAPPER_UPDATES: tuple[str, ...]

# What is wrapped says more about the result than the wrapper.
class wraps(Generic[_F]):
    def __init__(self, wrapped: _F, assigned: object = (), updated: object = ()) -> None: ...
    def __call__(self, wrapper: object) -> _F: ...
def update_wrapper(wrapper, wrapped, assigned=(), updated=()): return wrapped

class partial(Generic[_T]):
    func: Any
    args: tuple[Any, ...]
    keywords: dict[str, Any]
    def __init__(self, func: Callable[..., _T], /, *args: object, **keywords: object) -> None: ...
    def __call__(self, *args: object, **keywords: object) -> _T: ...
class partialmethod(Generic[_T]):
    func: Any
    args: tuple[Any, ...]
    keywords: dict[str, Any]
    def __init__(self, func: Callable[..., _T], /, *args: object, **keywords: object) -> None: ...

class cached_property(Generic[_T]):
    func: Any
    attrname: str
    def __init__(self, func: Callable[..., _T]) -> None: ...
    def __get__(self, instance: object, owner: object = None) -> _T: ...

class singledispatchmethod:
    dispatcher: Any
    func: Any
    def __init__(self, func: object) -> None: ...
    def register(self, cls: object, method: object = None) -> Any: ...
def singledispatch(func): return func

def cache(user_function): return user_function
def lru_cache(maxsize: object = 128, typed: bool = False) -> Any: ...
def total_ordering(cls): return cls
def cmp_to_key(func: object) -> Any: ...
def reduce(function: Callable[[_S, _T], _S], iterable: Iterable[_T], initial: _S = None) -> _S: ...
