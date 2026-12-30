"""Run Frigg CLI commands and MCP sessions over stdio or HTTP for the proving ground."""

import http.client
import json
import os
import pathlib
import select
import shutil
import signal
import socket
import subprocess
import tempfile
import threading
import time

PROTOCOL = "2025-11-25"


class ToolTimeout(RuntimeError):
    """The client deadline expired without a response, distinct from a server RPC error."""

    pass


class CommandFailed(RuntimeError):
    """Retain stdout and stderr from a failed CLI command for comparison across binaries."""

    def __init__(self, message: str, output: str):
        super().__init__(message)
        self.output = output


def sealed_environment(home: pathlib.Path) -> dict[str, str]:
    """Isolate HOME and expose only `rg` and `git` on PATH.

    Auto-discovered SCIP generators such as rust-analyzer would make navigation
    answers depend on the host's installed tools.
    """
    tools = home / "path"
    tools.mkdir(parents=True, exist_ok=True)
    for name in ("rg", "git"):
        target = shutil.which(name)
        if target is None:
            raise SystemExit(f"{name} is required on PATH")
        # Replace the symlink atomically: concurrent runs share this PATH.
        with tempfile.TemporaryDirectory(dir=home) as own:
            link = pathlib.Path(own) / name
            link.symlink_to(target)
            link.replace(tools / name)
    (home / "home").mkdir(exist_ok=True)
    return {"PATH": str(tools), "HOME": str(home / "home"), "LANG": "C.UTF-8", "RUST_LOG": "error"}


def flags(root: pathlib.Path, extra: list[str]) -> list[str]:
    options = ["--workspace-root", str(root)]
    if "--watch-mode" not in extra:
        options += ["--watch-mode", "off"]
    if "--semantic-runtime-enabled" not in extra:
        options += ["--semantic-runtime-enabled", "false"]
    return options + extra


def run_cli(binary, root, env, *command: str, extra=(), timeout=3600) -> dict:
    """Run a CLI command and return its wall time, peak RSS and `key=value` summary fields."""
    started = time.perf_counter()
    process = subprocess.Popen(
        [str(binary), *command, *flags(root, list(extra))],
        env=env,
        stdin=subprocess.DEVNULL,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
    )
    errors: list[bytes] = []
    drain = threading.Thread(target=lambda: errors.append(process.stderr.read()), daemon=True)
    drain.start()
    timer = threading.Timer(timeout, process.kill)
    timer.start()
    output = process.stdout.read().decode("utf-8", "replace")
    _, status, usage = os.wait4(process.pid, 0)
    wall = time.perf_counter() - started
    timer.cancel()
    drain.join(timeout=5)
    process.returncode = os.waitstatus_to_exitcode(status)
    if process.returncode != 0:
        detail = b"".join(errors).decode("utf-8", "replace")
        raise CommandFailed(
            f"{' '.join(command)} exited {process.returncode} for {root}\n{output}\n{detail}",
            output + detail,
        )
    fields = dict(part.split("=", 1) for part in output.split() if "=" in part)
    return {"wall_s": wall, "rss_kb": usage.ru_maxrss, "fields": fields}


class Session:
    """Issue MCP calls sequentially. Concurrent clients each need their own session."""

    def __init__(self):
        self._next_id = 0

    def _handshake(self, timeout: float) -> None:
        self._request(
            "initialize",
            {
                "protocolVersion": PROTOCOL,
                "capabilities": {},
                "clientInfo": {"name": "frigg-proving-ground", "version": "1"},
            },
            timeout,
        )
        self._notify("notifications/initialized")

    def call(self, tool: str, arguments: dict, timeout: float = 1800) -> tuple[dict, float]:
        """Return the structured answer (or error) and the seconds the client waited for it."""
        started = time.perf_counter()
        message = self._request("tools/call", {"name": tool, "arguments": arguments}, timeout)
        elapsed = time.perf_counter() - started
        if "error" in message:
            return {"rpc_error": message["error"]}, elapsed
        result = message["result"]
        structured = result.get("structuredContent")
        if structured is None or result.get("isError"):
            return {
                "tool_error": bool(result.get("isError")),
                "structured": structured,
                "content": result.get("content"),
            }, elapsed
        return structured, elapsed


class StdioServer(Session):
    """Own a Frigg child process for a single stdio session."""

    def __init__(self, binary, root, env, extra=()):
        super().__init__()
        self.process = subprocess.Popen(
            [str(binary), *flags(root, list(extra))],
            env=env,
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.DEVNULL,
        )
        self._buffer = bytearray()
        self._handshake(300)

    def _send(self, payload: dict) -> None:
        self.process.stdin.write(json.dumps(payload, separators=(",", ":")).encode() + b"\n")
        self.process.stdin.flush()

    def _notify(self, method: str) -> None:
        self._send({"jsonrpc": "2.0", "method": method})

    def _request(self, method: str, params: dict, timeout: float) -> dict:
        self._next_id += 1
        self._send({"jsonrpc": "2.0", "id": self._next_id, "method": method, "params": params})
        deadline = time.monotonic() + timeout
        descriptor = self.process.stdout.fileno()
        while True:
            end = self._buffer.find(b"\n")
            if end >= 0:
                line = bytes(self._buffer[:end])
                del self._buffer[: end + 1]
                message = json.loads(line)
                if message.get("id") == self._next_id:
                    return message
                continue
            remaining = deadline - time.monotonic()
            if remaining <= 0 or not select.select([descriptor], [], [], remaining)[0]:
                raise ToolTimeout(f"{method} gave no answer within {timeout}s")
            chunk = os.read(descriptor, 1 << 20)
            if not chunk:
                raise RuntimeError(f"frigg exited during {method} (code {self.process.poll()})")
            self._buffer += chunk

    def memory(self) -> dict:
        return process_memory(self.process.pid)

    def close(self) -> None:
        stop(self.process)

    def __enter__(self):
        return self

    def __exit__(self, *_):
        self.close()


class HttpServer:
    """Share one loopback `frigg serve` process across independent MCP sessions."""

    def __init__(self, binary, root, env, extra=()):
        with socket.socket() as probe:
            probe.bind(("127.0.0.1", 0))
            self.port = probe.getsockname()[1]
        self.process = subprocess.Popen(
            [str(binary), "serve", *flags(root, list(extra)), "--mcp-http-port", str(self.port)],
            env=env,
            stdin=subprocess.DEVNULL,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
        )
        deadline = time.monotonic() + 300
        while True:
            try:
                socket.create_connection(("127.0.0.1", self.port), timeout=1).close()
                return
            except OSError:
                if self.process.poll() is not None or time.monotonic() > deadline:
                    raise RuntimeError(f"frigg serve did not start ({self.process.poll()})")
                time.sleep(0.05)

    def session(self) -> "HttpSession":
        return HttpSession(self.port)

    def memory(self) -> dict:
        return process_memory(self.process.pid)

    def close(self) -> None:
        stop(self.process)

    def __enter__(self):
        return self

    def __exit__(self, *_):
        self.close()


class HttpSession(Session):
    """Track one MCP session ID and close it without stopping the shared server."""

    def __init__(self, port: int):
        super().__init__()
        self._connection = http.client.HTTPConnection("127.0.0.1", port)
        self._headers = {
            "Content-Type": "application/json",
            "Accept": "application/json, text/event-stream",
        }
        self._handshake(300)

    def _post(self, payload: dict, timeout: float) -> bytes:
        if self._connection.sock is None:
            self._connection.connect()
        # Enforce a request deadline: SSE keepalives can reset a socket timeout indefinitely.
        expired = threading.Event()
        connection = self._connection.sock

        def expire():
            expired.set()
            connection.shutdown(socket.SHUT_RDWR)

        timer = threading.Timer(timeout, expire)
        timer.start()
        try:
            self._connection.request("POST", "/mcp", json.dumps(payload).encode(), self._headers)
            response = self._connection.getresponse()
            body = response.read()
        except (OSError, http.client.HTTPException) as error:
            if expired.is_set():
                raise ToolTimeout(f"{payload['method']} gave no answer within {timeout}s") from error
            raise
        finally:
            timer.cancel()
        if response.status >= 400:
            raise RuntimeError(f"HTTP {response.status}: {body[:300]!r}")
        session = response.getheader("mcp-session-id")
        if session:
            self._headers["Mcp-Session-Id"] = session
            self._headers["MCP-Protocol-Version"] = PROTOCOL
        return body

    def _notify(self, method: str) -> None:
        self._post({"jsonrpc": "2.0", "method": method}, 30)

    def _request(self, method: str, params: dict, timeout: float) -> dict:
        self._next_id += 1
        payload = {"jsonrpc": "2.0", "id": self._next_id, "method": method, "params": params}
        body = self._post(payload, timeout)
        lines = body.split(b"\n")
        events = [line[5:] for line in lines if line.startswith(b"data:")] or [body]
        for event in events:
            if event.strip():
                message = json.loads(event)
                if message.get("id") == self._next_id:
                    return message
        raise RuntimeError(f"no answer to {method}: {body[:300]!r}")

    def close(self) -> None:
        try:
            self._connection.request("DELETE", "/mcp", headers=self._headers)
            self._connection.getresponse().read()
        except (OSError, http.client.HTTPException):
            pass
        self._connection.close()


def process_memory(pid: int) -> dict:
    """Read peak and current resident memory in KiB from Linux procfs."""
    fields = dict(
        line.split(":", 1)
        for line in pathlib.Path(f"/proc/{pid}/status").read_text().splitlines()
        if ":" in line
    )
    return {
        "peak_kb": int(fields["VmHWM"].split()[0]),
        "rss_kb": int(fields["VmRSS"].split()[0]),
    }


def stop(process: subprocess.Popen) -> None:
    if process.poll() is None:
        process.send_signal(signal.SIGTERM)
        try:
            process.wait(timeout=10)
        except subprocess.TimeoutExpired:
            process.kill()
            process.wait()
    for pipe in (process.stdin, process.stdout):
        if pipe is not None:
            pipe.close()
