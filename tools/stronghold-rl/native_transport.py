"""Bounded, persistent MCP stdio access to an already-running native bridge.

Only the owned MCP helper process is started or stopped. This module never
starts/injects/restarts the game and never treats a queued Lua job as completed.
"""
from __future__ import annotations

import io
import json
import os
import queue
import subprocess
import threading
import time
from pathlib import Path


PROTOCOL_VERSION = '2024-11-05'
DEFAULT_PIPE = r'\\.\pipe\dtnext-il2cpp-bridge'
LOCAL_PIPE_PREFIX = r'\\.\pipe' + chr(92)
MAX_RESPONSE_BYTES = 4 * 1024 * 1024
MAX_REQUEST_BYTES = 1024 * 1024
MAX_STDERR_BYTES = 4096
MAX_QUEUED_RESPONSES = 8
MAX_NOTIFICATIONS = 4096


class NativeTransportError(RuntimeError):
    """Connection or protocol failed; no automatic retry was performed."""


class NativeTimeoutError(NativeTransportError, TimeoutError):
    """A request exceeded its deadline; the owned helper was closed."""


class NativeRequestError(NativeTransportError):
    """A valid MCP/JSON-RPC response reported failure."""


def _timeout(value):
    if isinstance(value, bool) or not isinstance(value, int) or not 100 <= value <= 60000:
        raise ValueError('timeout_ms must be an integer in 100..60000')
    return value


def _message(value):
    """Keep errors bounded; never echo an entire protocol frame or stderr."""
    if isinstance(value, str):
        return value[:1024]
    return 'Native MCP request failed'


def _reject_constant(value):
    raise ValueError(f'Non-standard JSON constant: {value}')


class McpConnection:
    """One serial MCP session, also usable with a synthetic stdio test server."""

    def __init__(self, command, timeout_ms=5000):
        self.timeout_ms = _timeout(timeout_ms)
        if not isinstance(command, (list, tuple)) or not command or not all(isinstance(x, str) and x for x in command):
            raise ValueError('MCP command must be a nonempty argument list')
        self.command = tuple(command)
        self._closed = False
        self._failure = None
        self._responses = queue.Queue(maxsize=MAX_QUEUED_RESPONSES)
        self._request_lock = threading.RLock()
        self._state_lock = threading.Lock()
        self._write_lock = threading.Lock()
        self._writers = set()
        self._stderr = bytearray()
        self._notification_count = 0
        self._next_id = 1
        self.tools = {}
        self.server_info = {}
        flags = subprocess.CREATE_NO_WINDOW if os.name == 'nt' else 0
        self.process = subprocess.Popen(list(command), stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                        stderr=subprocess.PIPE, bufsize=0, creationflags=flags)
        # Keep stdin unbuffered for its timed writer, but avoid RawIOBase.readline
        # issuing one OS read per byte on multi-megabyte native responses.
        self._stdout_stream = io.BufferedReader(self.process.stdout, buffer_size=64 * 1024)
        self._stdout_thread = threading.Thread(target=self._read_stdout, name='native-mcp-stdout', daemon=True)
        self._stderr_thread = threading.Thread(target=self._read_stderr, name='native-mcp-stderr', daemon=True)
        self._stdout_thread.start()
        self._stderr_thread.start()
        try:
            result = self.request('initialize', {
                'protocolVersion': PROTOCOL_VERSION, 'capabilities': {},
                'clientInfo': {'name': 'doctoratenext-stronghold-native', 'version': '1'},
            })
            if (not isinstance(result, dict) or result.get('protocolVersion') != PROTOCOL_VERSION
                    or not isinstance(result.get('serverInfo'), dict)):
                raise NativeTransportError('Invalid MCP initialization result')
            self.server_info = result['serverInfo']
            self._send({'jsonrpc': '2.0', 'method': 'notifications/initialized'},
                       time.monotonic() + self.timeout_ms / 1000)
            self._discover_tools()
        except BaseException:
            self.close()
            raise

    @property
    def closed(self):
        return self._closed

    @property
    def stderr_tail(self):
        """Bounded diagnostic text, never automatically included in errors."""
        with self._state_lock:
            return bytes(self._stderr).decode('utf-8', errors='replace')

    def _record_failure(self, message):
        with self._state_lock:
            if self._closed or self._failure is not None:
                return
            self._failure = NativeTransportError(message)
        try:
            self._responses.put_nowait(None)
        except queue.Full:
            pass

    def _read_stdout(self):
        try:
            while not self._closed:
                line = self._stdout_stream.readline(MAX_RESPONSE_BYTES + 1)
                if not line:
                    self._record_failure('Native MCP helper closed stdout before a response')
                    return
                if len(line) > MAX_RESPONSE_BYTES:
                    self._record_failure('Native MCP response exceeded the 4 MiB line limit')
                    return
                if not line.endswith(b'\n'):
                    self._record_failure('Native MCP response was an incomplete line')
                    return
                try:
                    value = json.loads(line.decode('utf-8'), parse_constant=_reject_constant)
                except (ValueError, UnicodeError, RecursionError):
                    self._record_failure('Native MCP stdout contained invalid UTF-8 JSON')
                    return
                if not isinstance(value, dict) or value.get('jsonrpc') != '2.0':
                    self._record_failure('Native MCP response has an invalid JSON-RPC envelope')
                    return
                if 'id' not in value:
                    if not isinstance(value.get('method'), str):
                        self._record_failure('Native MCP notification has no method')
                        return
                    self._notification_count += 1
                    if self._notification_count > MAX_NOTIFICATIONS:
                        self._record_failure('Native MCP notification budget exceeded')
                        return
                    continue
                if ('method' in value or isinstance(value['id'], bool)
                        or not isinstance(value['id'], int) or value['id'] < 1):
                    self._record_failure('Native MCP returned an unexpected server request or response ID')
                    return
                if ('result' in value) == ('error' in value):
                    self._record_failure('Native MCP response must contain exactly one result or error')
                    return
                try:
                    self._responses.put_nowait(value)
                except queue.Full:
                    self._record_failure('Native MCP response queue budget exceeded')
                    return
        except (OSError, ValueError):
            self._record_failure('Native MCP stdout could not be read')

    def _read_stderr(self):
        try:
            while not self._closed:
                block = self.process.stderr.read(4096)
                if not block:
                    return
                with self._state_lock:
                    self._stderr.extend(block)
                    if len(self._stderr) > MAX_STDERR_BYTES:
                        del self._stderr[:-MAX_STDERR_BYTES]
        except (OSError, ValueError):
            return

    def _send(self, value, deadline):
        if self._closed:
            raise NativeTransportError('Native MCP connection is closed')
        try:
            raw = (json.dumps(value, ensure_ascii=False, allow_nan=False, separators=(',', ':')) + '\n').encode('utf-8')
        except (TypeError, ValueError, RecursionError) as error:
            raise ValueError('MCP request must be finite JSON data') from error
        if len(raw) > MAX_REQUEST_BYTES:
            raise ValueError('MCP request exceeds the 1 MiB limit')
        done = threading.Event()
        failure = []

        def write():
            try:
                with self._write_lock:
                    if self._closed or self.process.poll() is not None:
                        raise BrokenPipeError('owned helper is closed')
                    view = memoryview(raw)
                    while view:
                        written = self.process.stdin.write(view)
                        if not written:
                            raise BrokenPipeError('owned helper stopped accepting input')
                        view = view[written:]
                    self.process.stdin.flush()
            except (OSError, ValueError) as error:
                failure.append(error)
            finally:
                done.set()
                with self._state_lock:
                    self._writers.discard(threading.current_thread())

        writer = threading.Thread(target=write, name='native-mcp-write', daemon=True)
        with self._state_lock:
            self._writers.add(writer)
        writer.start()
        if not done.wait(max(0, deadline - time.monotonic())):
            raise NativeTimeoutError('Native MCP request write deadline exceeded; no retry was performed')
        writer.join(timeout=0.1)
        if failure:
            raise NativeTransportError('Native MCP helper did not accept the request') from failure[0]

    def _cancel(self, request_id):
        try:
            self._send({'jsonrpc': '2.0', 'method': 'notifications/cancelled',
                        'params': {'requestId': request_id, 'reason': 'Local request deadline exceeded'}},
                       time.monotonic() + 0.1)
        except (NativeTransportError, ValueError):
            pass

    def request(self, method, params=None, timeout_ms=None):
        timeout_ms = _timeout(self.timeout_ms if timeout_ms is None else timeout_ms)
        if not isinstance(method, str) or not method or not isinstance(params, (dict, type(None))):
            raise ValueError('MCP method and parameter object are required')
        with self._request_lock:
            if self._closed:
                raise NativeTransportError('Native MCP connection is closed')
            request_id = self._next_id
            self._next_id += 1
            deadline = time.monotonic() + timeout_ms / 1000
            try:
                self._send({'jsonrpc': '2.0', 'id': request_id, 'method': method,
                            'params': {} if params is None else params}, deadline)
                while True:
                    if self._failure is not None and self._responses.empty():
                        raise self._failure
                    remaining = deadline - time.monotonic()
                    if remaining <= 0:
                        raise NativeTimeoutError('Native MCP response deadline exceeded; no retry was performed')
                    try:
                        response = self._responses.get(timeout=remaining)
                    except queue.Empty:
                        raise NativeTimeoutError('Native MCP response deadline exceeded; no retry was performed') from None
                    if response is None:
                        raise self._failure or NativeTransportError('Native MCP helper ended before a response')
                    if response['id'] != request_id:
                        raise NativeTransportError('Native MCP response ID did not match the active request')
                    if 'error' in response:
                        error = response['error']
                        message = error.get('message') if isinstance(error, dict) else None
                        raise NativeRequestError(_message(message))
                    return response['result']
            except NativeTimeoutError:
                self._cancel(request_id)
                self.close()
                raise
            except NativeRequestError:
                raise
            except NativeTransportError:
                self.close()
                raise

    def _discover_tools(self):
        cursor = None
        seen_cursors = set()
        tools = {}
        for _ in range(16):
            result = self.request('tools/list', {} if cursor is None else {'cursor': cursor})
            if not isinstance(result, dict) or not isinstance(result.get('tools'), list):
                raise NativeTransportError('Native MCP tool catalog is invalid')
            for tool in result['tools']:
                name = tool.get('name') if isinstance(tool, dict) else None
                if not isinstance(name, str) or not name or len(name) > 128 or name in tools:
                    raise NativeTransportError('Native MCP tool catalog contains an invalid or duplicate name')
                tools[name] = tool
                if len(tools) > 1024:
                    raise NativeTransportError('Native MCP tool catalog exceeds the bounded tool limit')
            cursor = result.get('nextCursor')
            if cursor is None:
                self.tools = tools
                return
            if not isinstance(cursor, str) or not cursor or len(cursor) > 1024 or cursor in seen_cursors:
                raise NativeTransportError('Native MCP tool cursor is invalid or repeated')
            seen_cursors.add(cursor)
        raise NativeTransportError('Native MCP tool catalog exceeded the page limit')

    def call(self, name, arguments=None, timeout_ms=None):
        if not isinstance(name, str) or name not in self.tools:
            raise ValueError('Requested native tool was not advertised by the MCP server')
        if arguments is not None and not isinstance(arguments, dict):
            raise ValueError('Native tool arguments must be an object')
        timeout_ms = _timeout(self.timeout_ms if timeout_ms is None else timeout_ms)
        params = dict(arguments or {})
        if 'timeout_ms' in params and params['timeout_ms'] != timeout_ms:
            raise ValueError('Pass the deadline through timeout_ms, not a conflicting tool argument')
        params['timeout_ms'] = timeout_ms
        result = self.request('tools/call', {'name': name, 'arguments': params}, timeout_ms)
        if not isinstance(result, dict) or not isinstance(result.get('isError'), bool):
            self.close()
            raise NativeTransportError('Native MCP tool response has no explicit success/error state')
        if result['isError']:
            structured = result.get('structuredContent')
            message = structured.get('error') if isinstance(structured, dict) else None
            raise NativeRequestError(_message(message))
        if not isinstance(result.get('structuredContent'), dict):
            self.close()
            raise NativeTransportError('Native MCP tool response is missing structured content')
        return result['structuredContent']

    def close(self):
        with self._state_lock:
            if self._closed:
                return
            self._closed = True
            writers = tuple(self._writers)
        # A child refusing stdin can hold a write open. Stop that owned helper
        # before closing its stream; this never targets the game process.
        if any(writer.is_alive() for writer in writers) and self.process.poll() is None:
            self.process.kill()
        if self.process.stdin is not None:
            try:
                self.process.stdin.close()
            except (OSError, ValueError):
                pass
        try:
            self.process.wait(timeout=2)
        except subprocess.TimeoutExpired:
            self.process.kill()
            self.process.wait(timeout=2)
        for writer in writers:
            if writer is not threading.current_thread():
                writer.join(timeout=2)
        for reader in (self._stdout_thread, self._stderr_thread):
            if reader is not threading.current_thread():
                reader.join(timeout=2)
        for stream in (self._stdout_stream, self.process.stdout, self.process.stderr):
            if stream is not None:
                try:
                    stream.close()
                except (OSError, ValueError):
                    pass

    def __enter__(self):
        if self._closed:
            raise NativeTransportError('Native MCP connection is closed')
        return self

    def __exit__(self, exc_type, exc, traceback):
        self.close()


class NativeBridge(McpConnection):
    """Connect to the existing local native pipe through its advertised MCP CLI."""

    def __init__(self, bridge_exe: Path, pipe=DEFAULT_PIPE, timeout_ms=5000):
        executable = Path(bridge_exe).resolve()
        if not executable.is_file():
            raise FileNotFoundError('Native bridge MCP executable is not available')
        if not isinstance(pipe, str) or not pipe.startswith(LOCAL_PIPE_PREFIX) or len(pipe) > 256:
            raise ValueError('Native bridge requires a bounded local named-pipe path')
        self.bridge_exe = executable
        self.pipe = pipe
        super().__init__([str(executable), 'mcp', '--pipe', pipe], timeout_ms)
