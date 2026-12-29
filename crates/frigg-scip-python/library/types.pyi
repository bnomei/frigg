from typing import Any

class ModuleType:
    __name__: str
    __file__: str
    __doc__: str
    __dict__: dict[str, Any]
    def __init__(self, name: str, doc: str = "") -> None: ...
    # Nobody knows which module it is.
    def __getattr__(self, name: str) -> Any: ...

class SimpleNamespace:
    def __init__(self, **values: object) -> None: ...
    def __getattr__(self, name: str) -> Any: ...
