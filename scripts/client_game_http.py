"""Local HTTP driver for isolated DoctorateNext game accounts."""

import http.client
import json
import time

from client_common import elapsed


class GameHTTPError(ValueError):
    def __init__(self, path, status, message):
        self.status = status
        self.message = message
        super().__init__(f"{path} HTTP {status} {message}".rstrip())


class GameHTTP:
    def __init__(self, game_port, uid="1", timeout=15):
        self.port = game_port
        self.uid = str(uid)
        self.timeout = timeout
        self.headers = {"Content-Type": "application/json"}
        self.requests = []

    def post(self, path, data=None, *, expected_status=200, expected_result=0):
        start = time.monotonic()
        row = {"path": path}
        self.requests.append(row)
        conn = http.client.HTTPConnection("127.0.0.1", self.port, timeout=self.timeout)
        try:
            body = json.dumps({} if data is None else data).encode()
            conn.request("POST", path, body, self.headers)
            response = conn.getresponse()
            row["status"] = response.status
            try:
                result = json.load(response)
            except (UnicodeError, json.JSONDecodeError):
                raise GameHTTPError(path, response.status, "无效 JSON 响应") from None
            if response.status != expected_status:
                message = str(result.get("msg", ""))[:160]
                raise GameHTTPError(path, response.status, message)
            if expected_result is not None and result.get("result", 0) != expected_result:
                raise ValueError(f"{path} result 与预期 {expected_result!r} 不符")
            return result
        finally:
            conn.close()
            row["ms"] = elapsed(start)

    def login(self):
        reply = self.post("/account/login", {"token": self.uid})
        if reply["uid"] != self.uid:
            raise ValueError("测试服返回的玩家与指定账号不符")
        self.headers.update(uid=self.uid, secret=reply["secret"])

    def sync(self):
        return self.post("/account/syncData")["user"]

    def relogin(self):
        self.post("/online/v1/loginout", {"token": self.uid, "type": 0})
        self.headers = {"Content-Type": "application/json"}
        self.login()
        self.post("/online/v1/loginout", {"token": self.uid, "type": 1})
        return self.sync()
