from typing import Any

class NonCallableMock:
    return_value: Any
    side_effect: Any
    called: bool
    call_count: int
    call_args: Any
    call_args_list: Any
    mock_calls: Any
    method_calls: Any
    def __init__(
        self, spec: object = None, wraps: object = None, name: object = None,
        spec_set: object = None, side_effect: object = None, return_value: object = None,
        unsafe: bool = False, **kwargs: object,
    ) -> None: ...
    # It stands for something else, which can be of the project.
    def __getattr__(self, name: str) -> Any: ...
    def assert_called(self) -> None: ...
    def assert_called_once(self) -> None: ...
    # The names in these calls are those of parameters of what the mock stands for.
    assert_called_with: Any
    assert_called_once_with: Any
    assert_any_call: Any
    assert_has_calls: Any
    def assert_not_called(self) -> None: ...
    def attach_mock(self, mock: object, attribute: str) -> None: ...
    configure_mock: Any
    def mock_add_spec(self, spec: object, spec_set: bool = False) -> None: ...
    def reset_mock(self, *args: object, **kwargs: object) -> None: ...

class Mock(NonCallableMock):
    __call__: Any

class NonCallableMagicMock(NonCallableMock): ...
class MagicMock(Mock): ...

class AsyncMock(Mock):
    await_count: int
    await_args: Any
    await_args_list: Any
    def assert_awaited(self) -> None: ...
    def assert_awaited_once(self) -> None: ...
    assert_awaited_with: Any
    assert_awaited_once_with: Any
    assert_any_await: Any
    assert_has_awaits: Any
    def assert_not_awaited(self) -> None: ...

class PropertyMock(Mock): ...

class _Call:
    __call__: Any
    def __getattr__(self, name: str) -> Any: ...
call: _Call
