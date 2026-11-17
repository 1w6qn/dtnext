"""Async Node pipe responses using one reader per requested response.

Readers are idle between reset/step replies, allowing the existing synchronous
set_configs/stats/describe protocol to keep exclusive ownership of each pipe.
"""
import queue
import threading


class AsyncPool:
    def __init__(self, envs):
        self.envs = envs
        self.ready = queue.Queue()
        self.requests = [queue.Queue() for _ in envs]
        self.pending = [False] * len(envs)
        self.active = [True] * len(envs)
        self.closing = threading.Event()
        self.threads = [threading.Thread(target=self._reader, args=(i,), daemon=True,
                                         name=f"stronghold-pipe-{i}") for i in range(len(envs))]
        for thread in self.threads:
            thread.start()

    def _reader(self, i):
        while self.requests[i].get() is not None:
            try:
                batch = self.envs[i].wait()
                self.ready.put((i, batch, None))
            except Exception as error:
                if not self.closing.is_set():
                    self.ready.put((i, None, error))
                return

    def _request(self, i, send):
        if self.closing.is_set() or self.pending[i] or not self.active[i]:
            raise RuntimeError(f"Environment {i} already has a pending response, or the pool is closing")
        send()
        self.pending[i] = True
        self.requests[i].put(True)

    def reset(self):
        for i, env in enumerate(self.envs):
            self._request(i, env.reset_async)

    def poll(self, timeout=None):
        try:
            item = self.ready.get(timeout=timeout)
        except queue.Empty:
            return
        # Take a bounded snapshot: yielded callers may immediately schedule more work.
        items = [item]
        for _ in range(len(self.envs) - 1):
            try:
                items.append(self.ready.get_nowait())
            except queue.Empty:
                break
        for i, batch, error in items:
            self.pending[i] = False
            if error is not None:
                raise RuntimeError(f"Environment {i} pipe failed") from error
            yield i, batch

    def step(self, i, actions):
        self._request(i, lambda: self.envs[i].step_async(actions))

    def unregister(self, i):
        if self.pending[i]:
            raise RuntimeError(f"Environment {i} still has a pending response")
        self.active[i] = False
        self.requests[i].put(None)
        self.threads[i].join(timeout=5)
        if self.threads[i].is_alive():
            raise RuntimeError(f"Environment {i} reader did not unregister")

    def close(self):
        self.closing.set()
        errors = []
        for i, env in enumerate(self.envs):
            try:
                env.close()
            except Exception as error:
                if env.p.poll() is None:
                    env.p.kill()
                    env.p.wait(timeout=5)
                errors.append(str(error))
            finally:
                self.requests[i].put(None)
        for thread in self.threads:
            thread.join(timeout=5)
        if any(thread.is_alive() for thread in self.threads):
            raise RuntimeError("An owned pipe reader failed to exit")
        if errors:
            raise RuntimeError(f"Environment shutdown errors: {errors}")
