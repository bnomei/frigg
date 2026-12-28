from typing import Any

class Field:
    name: str
    type: Any
    default: Any
    default_factory: Any
    init: bool
    repr: bool
    hash: Any
    compare: bool
    metadata: Any
    kw_only: bool
class FrozenInstanceError(AttributeError): ...
class InitVar: ...

MISSING: Any
KW_ONLY: Any

def dataclass(cls=None, /, **options: object): return cls
def field(**options: object) -> Any: ...
def fields(class_or_instance: object) -> tuple[Field, ...]: ...
def asdict(obj: object, *, dict_factory: object = dict) -> dict[str, Any]: ...
def astuple(obj: object, *, tuple_factory: object = tuple) -> tuple[Any, ...]: ...
def make_dataclass(cls_name: str, fields: object, **options: object) -> Any: ...
def replace(obj, /, **changes: object): return obj
def is_dataclass(obj: object) -> bool: ...
