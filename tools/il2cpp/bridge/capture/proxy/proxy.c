// 官方客户端 HTTP 抓包代理（d3dcompiler_47.dll 代理）。
//
// 加载方式：把同目录的官方 d3dcompiler_47.dll 改名为 d3dcompiler_47_orig.dll，
// 本 DLL 以 d3dcompiler_47.dll 的名字加载；导出表在 d3dcompiler_47.def 里转发给原名 DLL，
// 因此渲染路径零改动。本 DLL 额外做两件事：
//
//   1. 对进程内已加载模块做 IAT 打补丁，拦截 WinHTTP API（UnityWebRequest / Qt WebEngine
//      在 Windows 上走 WinHTTP）与 libssl 的 SSL_read/SSL_write（libcurl 栈）。
//   2. 把成对的请求/响应整理成管理面「抓包」页的条目，POST 到 dtnext 管理面
//      `/admin/v1/capture/ingest`（本机 127.0.0.1，Bearer token 由 ini 提供）。
//
// 只用于本机协议对照研究：不落盘、不改游戏逻辑、不绕过登录；抓包内容与风险自担。

#define WIN32_LEAN_AND_MEAN
#define _CRT_SECURE_NO_WARNINGS
#include <windows.h>
#include <winhttp.h>
#include <winsock2.h>
#include <ws2tcpip.h>
#include <tlhelp32.h>
#include <stdarg.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#define MAX_BODY_DEFAULT (16 * 1024)
#define QUEUE_CAPACITY 128
#define MAX_TRACKED 512

// ---------------------------------------------------------------------------
// 基础工具
// ---------------------------------------------------------------------------

static void log_line(const char *fmt, ...) {
    wchar_t path[MAX_PATH];
    DWORD n = GetEnvironmentVariableW(L"TEMP", path, MAX_PATH - 40);
    if (n == 0 || n >= MAX_PATH - 40) return;
    wcscat(path, L"\\dtnext-client-capture.log");
    FILE *f = NULL;
    if (_wfopen_s(&f, path, L"a") != 0 || f == NULL) return;
    SYSTEMTIME st;
    GetLocalTime(&st);
    fprintf(f, "%04d-%02d-%02d %02d:%02d:%02d.%03d pid=%lu ", st.wYear, st.wMonth, st.wDay,
            st.wHour, st.wMinute, st.wSecond, st.wMilliseconds, (unsigned long)GetCurrentProcessId());
    va_list ap;
    va_start(ap, fmt);
    vfprintf(f, fmt, ap);
    va_end(ap);
    fputc('\n', f);
    fclose(f);
}

static uint64_t now_ms(void) { return GetTickCount64(); }

static void copy_wstr(char *dst, size_t cap, LPCWSTR src) {
    if (cap == 0) return;
    dst[0] = '\0';
    if (!src) return;
    if (WideCharToMultiByte(CP_UTF8, 0, src, -1, dst, (int)cap - 1, NULL, NULL) <= 0) dst[0] = '\0';
    dst[cap - 1] = '\0';
}

static int utf8_valid(const unsigned char *s, size_t len) {
    size_t i = 0;
    while (i < len) {
        unsigned char c = s[i];
        if (c < 0x80) { i++; continue; }
        size_t need;
        if ((c & 0xE0) == 0xC0) need = 1;
        else if ((c & 0xF0) == 0xE0) need = 2;
        else if ((c & 0xF8) == 0xF0) need = 3;
        else return 0;
        if (i + need >= len) return 0;
        for (size_t k = 1; k <= need; k++)
            if ((s[i + k] & 0xC0) != 0x80) return 0;
        i += need + 1;
    }
    return 1;
}

static void trim(char *s) {
    size_t n = strlen(s);
    while (n > 0 && (s[n - 1] == '\r' || s[n - 1] == '\n' || s[n - 1] == ' ' || s[n - 1] == '\t'))
        s[--n] = '\0';
    char *p = s;
    while (*p == ' ' || *p == '\t') p++;
    if (p != s) memmove(s, p, strlen(p) + 1);
}

// ---------------------------------------------------------------------------
// 配置（同目录 d3dcompiler_47.capture.ini）
// ---------------------------------------------------------------------------

static char g_ingest_host[64] = "127.0.0.1";
static int g_ingest_port = 8444;
static char g_ingest_path[160] = "/admin/v1/capture/ingest";
static char g_token[256] = "";
static char g_source[64] = "official-pc";
static int g_max_body = MAX_BODY_DEFAULT;
static int g_enabled = 1;
static int g_debug = 0;

static void load_config(HMODULE self) {
    wchar_t path[MAX_PATH];
    if (GetModuleFileNameW(self, path, MAX_PATH) == 0) return;
    wchar_t *slash = wcsrchr(path, L'\\');
    if (!slash) return;
    size_t dir_len = (size_t)(slash - path) + 1;
    const wchar_t *name = L"d3dcompiler_47.capture.ini";
    if (dir_len + 32 >= MAX_PATH) return;
    wcscpy(path + dir_len, name);
    FILE *f = NULL;
    if (_wfopen_s(&f, path, L"r") != 0 || f == NULL) {
        log_line("config not found: %ls (capture disabled)", path);
        g_enabled = 0;
        return;
    }
    char line[1024];
    while (fgets(line, sizeof(line), f)) {
        trim(line);
        if (line[0] == '#' || line[0] == ';' || line[0] == '\0') continue;
        char *eq = strchr(line, '=');
        if (!eq) continue;
        *eq = '\0';
        char *key = line;
        char *val = eq + 1;
        trim(key);
        trim(val);
        if (strcmp(key, "ingest_host") == 0) strncpy(g_ingest_host, val, sizeof(g_ingest_host) - 1);
        else if (strcmp(key, "ingest_port") == 0) g_ingest_port = atoi(val);
        else if (strcmp(key, "ingest_path") == 0) strncpy(g_ingest_path, val, sizeof(g_ingest_path) - 1);
        else if (strcmp(key, "token") == 0) strncpy(g_token, val, sizeof(g_token) - 1);
        else if (strcmp(key, "source") == 0) strncpy(g_source, val, sizeof(g_source) - 1);
        else if (strcmp(key, "max_body") == 0) g_max_body = atoi(val);
        else if (strcmp(key, "enabled") == 0) g_enabled = atoi(val) != 0;
        else if (strcmp(key, "debug") == 0) g_debug = atoi(val) != 0;
    }
    fclose(f);
    if (g_max_body < 256) g_max_body = 256;
    if (g_max_body > 256 * 1024) g_max_body = 256 * 1024;
    log_line("config: ingest=%s:%d%s source=%s max_body=%d enabled=%d token=%s", g_ingest_host,
             g_ingest_port, g_ingest_path, g_source, g_max_body, g_enabled,
             g_token[0] ? "(set)" : "(empty)");
}

// ---------------------------------------------------------------------------
// 上报队列
// ---------------------------------------------------------------------------

typedef struct {
    char method[16];
    char host[128];
    char path[512];
    char query[512];
    int status;
    uint64_t duration_ms;
    char uid[64];
    char ua[256];
    char *req_body;
    size_t req_len;
    int req_truncated;
    char *resp_body;
    size_t resp_len;
    int resp_truncated;
    char note[256];
} Record;

static Record *g_queue[QUEUE_CAPACITY];
static int g_q_head = 0, g_q_count = 0;
static CRITICAL_SECTION g_q_lock;
static CRITICAL_SECTION g_state_lock;
static HANDLE g_q_event = NULL;
static int g_started = 0;

static void enqueue(Record *rec) {
    if (!rec) return;
    EnterCriticalSection(&g_q_lock);
    if (g_q_count == QUEUE_CAPACITY) {
        Record *old = g_queue[g_q_head];
        g_queue[g_q_head] = NULL;
        g_q_head = (g_q_head + 1) % QUEUE_CAPACITY;
        g_q_count--;
        free(old ? old->req_body : NULL);
        if (old) free(old->resp_body);
        free(old);
    }
    g_queue[(g_q_head + g_q_count) % QUEUE_CAPACITY] = rec;
    g_q_count++;
    LeaveCriticalSection(&g_q_lock);
    if (g_q_event) SetEvent(g_q_event);
}

static Record *dequeue(void) {
    Record *out = NULL;
    EnterCriticalSection(&g_q_lock);
    if (g_q_count > 0) {
        out = g_queue[g_q_head];
        g_queue[g_q_head] = NULL;
        g_q_head = (g_q_head + 1) % QUEUE_CAPACITY;
        g_q_count--;
    }
    LeaveCriticalSection(&g_q_lock);
    return out;
}

static void free_record(Record *r) {
    if (!r) return;
    free(r->req_body);
    free(r->resp_body);
    free(r);
}

// ---------------------------------------------------------------------------
// JSON / HTTP 上报
// ---------------------------------------------------------------------------

typedef struct {
    char *data;
    size_t len, cap;
} Buf;

static void buf_reserve(Buf *b, size_t extra) {
    if (b->len + extra + 1 <= b->cap) return;
    size_t cap = b->cap ? b->cap : 1024;
    while (cap < b->len + extra + 1) cap *= 2;
    char *nd = (char *)realloc(b->data, cap);
    if (!nd) return;
    b->data = nd;
    b->cap = cap;
}

static void buf_append(Buf *b, const char *s, size_t n) {
    buf_reserve(b, n);
    if (!b->data) return;
    memcpy(b->data + b->len, s, n);
    b->len += n;
    b->data[b->len] = '\0';
}

static void buf_str(Buf *b, const char *s) {
    if (s) buf_append(b, s, strlen(s));
}

static void buf_json_string(Buf *b, const char *s) {
    if (!s) { buf_str(b, "null"); return; }
    buf_str(b, "\"");
    for (const unsigned char *p = (const unsigned char *)s; *p; p++) {
        char tmp[8];
        switch (*p) {
        case '"': buf_str(b, "\\\""); break;
        case '\\': buf_str(b, "\\\\"); break;
        case '\n': buf_str(b, "\\n"); break;
        case '\r': buf_str(b, "\\r"); break;
        case '\t': buf_str(b, "\\t"); break;
        default:
            if (*p < 0x20) {
                snprintf(tmp, sizeof(tmp), "\\u%04x", *p);
                buf_str(b, tmp);
            } else {
                buf_append(b, (const char *)p, 1);
            }
        }
    }
    buf_str(b, "\"");
}

static void send_all(SOCKET sock, const char *data, size_t len) {
    size_t off = 0;
    while (off < len) {
        int n = send(sock, data + off, (int)(len - off), 0);
        if (n <= 0) return;
        off += (size_t)n;
    }
}

static int post_json(const char *body, size_t body_len) {
    SOCKET sock = socket(AF_INET, SOCK_STREAM, IPPROTO_TCP);
    if (sock == INVALID_SOCKET) return 0;
    struct sockaddr_in addr;
    memset(&addr, 0, sizeof(addr));
    addr.sin_family = AF_INET;
    addr.sin_port = htons((u_short)g_ingest_port);
    addr.sin_addr.s_addr = inet_addr(g_ingest_host);
    if (addr.sin_addr.s_addr == INADDR_NONE) {
        struct hostent *he = gethostbyname(g_ingest_host);
        if (!he || !he->h_addr_list[0]) { closesocket(sock); return 0; }
        memcpy(&addr.sin_addr, he->h_addr_list[0], 4);
    }
    if (connect(sock, (struct sockaddr *)&addr, sizeof(addr)) != 0) {
        closesocket(sock);
        return 0;
    }
    Buf head = {0};
    char line[768];
    snprintf(line, sizeof(line),
             "POST %s HTTP/1.1\r\nHost: %s:%d\r\nContent-Type: application/json\r\n"
             "Authorization: Bearer %s\r\nContent-Length: %zu\r\nConnection: close\r\n\r\n",
             g_ingest_path, g_ingest_host, g_ingest_port, g_token, body_len);
    buf_str(&head, line);
    send_all(sock, head.data, head.len);
    send_all(sock, body, body_len);
    free(head.data);
    char resp[512];
    int n = recv(sock, resp, sizeof(resp) - 1, 0);
    closesocket(sock);
    if (n <= 0) return 0;
    resp[n] = '\0';
    return strstr(resp, " 200") != NULL;
}

static void relay_record(Record *rec) {
    if (g_debug) log_line("relay-record req=%p/%zu resp=%p/%zu", (void *)rec->req_body, rec->req_len, (void *)rec->resp_body, rec->resp_len);
    Buf b = {0};
    char num[64];
    buf_str(&b, "{\"source\":");
    buf_json_string(&b, g_source);
    buf_str(&b, ",\"items\":[{\"method\":");
    buf_json_string(&b, rec->method[0] ? rec->method : "GET");
    buf_str(&b, ",\"path\":");
    buf_json_string(&b, rec->path);
    buf_str(&b, ",\"query\":");
    buf_json_string(&b, rec->query);
    snprintf(num, sizeof(num), ",\"status\":%d", rec->status);
    buf_str(&b, num);
    snprintf(num, sizeof(num), ",\"durationMs\":%llu", (unsigned long long)rec->duration_ms);
    buf_str(&b, num);
    buf_str(&b, ",\"uid\":");
    if (rec->uid[0]) buf_json_string(&b, rec->uid); else buf_str(&b, "null");
    buf_str(&b, ",\"userAgent\":");
    if (rec->ua[0]) buf_json_string(&b, rec->ua); else buf_str(&b, "null");
    if (rec->req_body) { buf_str(&b, ",\"reqBody\":"); buf_json_string(&b, rec->req_body); }
    if (rec->resp_body) { buf_str(&b, ",\"respBody\":"); buf_json_string(&b, rec->resp_body); }
    if (rec->note[0]) { buf_str(&b, ",\"note\":"); buf_json_string(&b, rec->note); }
    buf_str(&b, "}]}");
    if (b.data) {
        int ok = post_json(b.data, b.len);
        if (g_debug) log_line("relay %s %s -> %s", rec->method, rec->path, ok ? "ok" : "fail");
        free(b.data);
    }
}

static DWORD WINAPI relay_thread(LPVOID param) {
    (void)param;
    WSADATA wsa;
    WSAStartup(MAKEWORD(2, 2), &wsa);
    for (;;) {
        WaitForSingleObject(g_q_event, 500);
        Record *rec;
        while ((rec = dequeue()) != NULL) {
            relay_record(rec);
            free_record(rec);
        }
    }
    return 0;
}

// ---------------------------------------------------------------------------
// WinHTTP 请求跟踪
// ---------------------------------------------------------------------------

typedef struct ReqState {
    HINTERNET handle;
    char method[16];
    char host[128];
    char path[512];
    char query[512];
    char uid[64];
    char ua[256];
    char *req_body;
    size_t req_len;
    char *resp_body;
    size_t resp_len;
    size_t resp_total;
    int status;
    uint64_t start_ms;
    struct ReqState *next;
} ReqState;

typedef struct HostState {
    HINTERNET handle;
    char host[128];
    char ua[256];
    struct HostState *next;
} HostState;

static ReqState *g_requests = NULL;
static HostState *g_hosts = NULL;

static void remember_host(HINTERNET handle, const char *host) {
    if (!handle) return;
    HostState *hs = (HostState *)calloc(1, sizeof(HostState));
    if (!hs) return;
    hs->handle = handle;
    if (host) strncpy(hs->host, host, sizeof(hs->host) - 1);
    EnterCriticalSection(&g_state_lock);
    hs->next = g_hosts;
    g_hosts = hs;
    LeaveCriticalSection(&g_state_lock);
}

static void remember_ua(HINTERNET handle, const char *ua) {
    if (!handle || !ua || !ua[0]) return;
    EnterCriticalSection(&g_state_lock);
    for (HostState *hs = g_hosts; hs; hs = hs->next)
        if (hs->handle == handle) { strncpy(hs->ua, ua, sizeof(hs->ua) - 1); break; }
    LeaveCriticalSection(&g_state_lock);
}

static void host_for(HINTERNET connect_handle, char *out, size_t cap) {
    out[0] = '\0';
    EnterCriticalSection(&g_state_lock);
    for (HostState *hs = g_hosts; hs; hs = hs->next)
        if (hs->handle == connect_handle) { strncpy(out, hs->host, cap - 1); break; }
    LeaveCriticalSection(&g_state_lock);
}

static ReqState *request_for(HINTERNET handle) {
    for (ReqState *rs = g_requests; rs; rs = rs->next)
        if (rs->handle == handle) return rs;
    return NULL;
}

static void append_bytes(char **buf, size_t *len, const void *data, size_t n, int limit) {
    if (!data || n == 0 || *len >= (size_t)limit) return;
    size_t take = n;
    if (*len + take > (size_t)limit) take = (size_t)limit - *len;
    char *nb = (char *)realloc(*buf, *len + take + 1);
    if (!nb) return;
    *buf = nb;
    memcpy(nb + *len, data, take);
    *len += take;
    nb[*len] = '\0';
}

static void parse_header_fields(ReqState *rs, const char *headers) {
    const char *p = headers;
    while (p && *p) {
        const char *end = strstr(p, "\r\n");
        size_t n = end ? (size_t)(end - p) : strlen(p);
        if (n > 0) {
            char line[512];
            size_t take = n < sizeof(line) - 1 ? n : sizeof(line) - 1;
            memcpy(line, p, take);
            line[take] = '\0';
            char *colon = strchr(line, ':');
            if (colon) {
                *colon = '\0';
                char *value = colon + 1;
                while (*value == ' ' || *value == '\t') value++;
                if (_stricmp(line, "user-agent") == 0) strncpy(rs->ua, value, sizeof(rs->ua) - 1);
                else if (_stricmp(line, "uid") == 0) strncpy(rs->uid, value, sizeof(rs->uid) - 1);
            }
        }
        if (!end) break;
        p = end + 2;
    }
}

typedef HINTERNET(WINAPI *WinHttpOpen_t)(LPCWSTR, DWORD, LPCWSTR, LPCWSTR, DWORD);
typedef HINTERNET(WINAPI *WinHttpConnect_t)(HINTERNET, LPCWSTR, INTERNET_PORT, DWORD);
typedef HINTERNET(WINAPI *WinHttpOpenRequest_t)(HINTERNET, LPCWSTR, LPCWSTR, LPCWSTR, LPCWSTR, LPCWSTR *, DWORD);
typedef BOOL(WINAPI *WinHttpSendRequest_t)(HINTERNET, LPCWSTR, DWORD, LPVOID, DWORD, DWORD, DWORD_PTR, DWORD);
typedef BOOL(WINAPI *WinHttpWriteData_t)(HINTERNET, LPCVOID, DWORD, LPDWORD);
typedef BOOL(WINAPI *WinHttpReceiveResponse_t)(HINTERNET, LPVOID);
typedef BOOL(WINAPI *WinHttpReadData_t)(HINTERNET, LPVOID, DWORD, LPDWORD);
typedef BOOL(WINAPI *WinHttpCloseHandle_t)(HINTERNET);
typedef BOOL(WINAPI *WinHttpAddRequestHeaders_t)(HINTERNET, LPCWSTR, DWORD, DWORD);
typedef BOOL(WINAPI *WinHttpQueryHeaders_t)(HINTERNET, DWORD, LPCWSTR, LPVOID, LPDWORD, LPDWORD);

static WinHttpOpen_t real_WinHttpOpen = NULL;
static WinHttpConnect_t real_WinHttpConnect = NULL;
static WinHttpOpenRequest_t real_WinHttpOpenRequest = NULL;
static WinHttpSendRequest_t real_WinHttpSendRequest = NULL;
static WinHttpWriteData_t real_WinHttpWriteData = NULL;
static WinHttpReceiveResponse_t real_WinHttpReceiveResponse = NULL;
static WinHttpReadData_t real_WinHttpReadData = NULL;
static WinHttpCloseHandle_t real_WinHttpCloseHandle = NULL;
static WinHttpAddRequestHeaders_t real_WinHttpAddRequestHeaders = NULL;
static WinHttpQueryHeaders_t real_WinHttpQueryHeaders = NULL;

static void track_send_headers(ReqState *rs, LPCWSTR headers, DWORD len) {
    if (!rs || !headers) return;
    DWORD wlen = len;
    if (wlen == (DWORD)-1) wlen = (DWORD)wcslen(headers);
    if (wlen == 0) return;
    int chars = (int)(wlen / sizeof(wchar_t));
    if (chars <= 0 || chars > 8192) return;
    char *narrow = (char *)malloc((size_t)chars * 4 + 1);
    if (!narrow) return;
    int n = WideCharToMultiByte(CP_UTF8, 0, headers, chars, narrow, chars * 4, NULL, NULL);
    if (n > 0) {
        narrow[n] = '\0';
        parse_header_fields(rs, narrow);
    }
    free(narrow);
}

static BOOL WINAPI hook_WinHttpQueryHeaders(HINTERNET h, DWORD info_level, LPCWSTR name,
                                            LPVOID buffer, LPDWORD buffer_len, LPDWORD index) {
    return real_WinHttpQueryHeaders(h, info_level, name, buffer, buffer_len, index);
}

static HINTERNET WINAPI hook_WinHttpOpen(LPCWSTR agent, DWORD access, LPCWSTR proxy, LPCWSTR bypass, DWORD flags) {
    HINTERNET h = real_WinHttpOpen(agent, access, proxy, bypass, flags);
    if (h) {
        char ua[256];
        copy_wstr(ua, sizeof(ua), agent);
        remember_host(h, "");
        remember_ua(h, ua);
    }
    return h;
}

static HINTERNET WINAPI hook_WinHttpConnect(HINTERNET session, LPCWSTR server, INTERNET_PORT port, DWORD reserved) {
    HINTERNET h = real_WinHttpConnect(session, server, port, reserved);
    if (h) {
        char host[128];
        copy_wstr(host, sizeof(host), server);
        if (port && port != INTERNET_DEFAULT_HTTPS_PORT && port != INTERNET_DEFAULT_HTTP_PORT) {
            size_t n = strlen(host);
            snprintf(host + n, sizeof(host) - n, ":%u", (unsigned)port);
        }
        remember_host(h, host);
    }
    return h;
}

static HINTERNET WINAPI hook_WinHttpOpenRequest(HINTERNET connect, LPCWSTR verb, LPCWSTR object,
                                                LPCWSTR version, LPCWSTR referrer, LPCWSTR *accept,
                                                DWORD flags) {
    HINTERNET h = real_WinHttpOpenRequest(connect, verb, object, version, referrer, accept, flags);
    if (!h) return h;
    ReqState *rs = (ReqState *)calloc(1, sizeof(ReqState));
    if (!rs) return h;
    rs->handle = h;
    if (verb) copy_wstr(rs->method, sizeof(rs->method), verb); else strcpy(rs->method, "GET");
    char full[1024];
    copy_wstr(full, sizeof(full), object);
    char *qmark = strchr(full, '?');
    if (qmark) {
        *qmark = '\0';
        strncpy(rs->query, qmark + 1, sizeof(rs->query) - 1);
    }
    strncpy(rs->path, full[0] ? full : "/", sizeof(rs->path) - 1);
    host_for(connect, rs->host, sizeof(rs->host));
    EnterCriticalSection(&g_state_lock);
    for (HostState *hs = g_hosts; hs; hs = hs->next)
        if (hs->handle == connect && hs->ua[0]) { strncpy(rs->ua, hs->ua, sizeof(rs->ua) - 1); break; }
    rs->next = g_requests;
    g_requests = rs;
    LeaveCriticalSection(&g_state_lock);
    return h;
}

static BOOL WINAPI hook_WinHttpSendRequest(HINTERNET h, LPCWSTR headers, DWORD headers_len,
                                           LPVOID optional, DWORD optional_len, DWORD total_len,
                                           DWORD_PTR context, DWORD flags) {
    EnterCriticalSection(&g_state_lock);
    ReqState *rs = request_for(h);
    if (rs) {
        rs->start_ms = now_ms();
        if (optional && optional_len)
            append_bytes(&rs->req_body, &rs->req_len, optional, optional_len, g_max_body);
    }
    LeaveCriticalSection(&g_state_lock);
    if (rs) track_send_headers(rs, headers, headers_len);
    BOOL ok = real_WinHttpSendRequest(h, headers, headers_len, optional, optional_len, total_len, context, flags);
    if (!ok && rs) rs->status = -1;
    return ok;
}

static BOOL WINAPI hook_WinHttpWriteData(HINTERNET h, LPCVOID buffer, DWORD len, LPDWORD written) {
    BOOL ok = real_WinHttpWriteData(h, buffer, len, written);
    if (ok && buffer && len) {
        EnterCriticalSection(&g_state_lock);
        ReqState *rs = request_for(h);
        if (rs) append_bytes(&rs->req_body, &rs->req_len, buffer, len, g_max_body);
        LeaveCriticalSection(&g_state_lock);
    }
    return ok;
}

static BOOL WINAPI hook_WinHttpAddRequestHeaders(HINTERNET h, LPCWSTR headers, DWORD len, DWORD mods) {
    BOOL ok = real_WinHttpAddRequestHeaders(h, headers, len, mods);
    if (ok && headers) {
        EnterCriticalSection(&g_state_lock);
        ReqState *rs = request_for(h);
        LeaveCriticalSection(&g_state_lock);
        if (rs) track_send_headers(rs, headers, len);
    }
    return ok;
}

static BOOL WINAPI hook_WinHttpReceiveResponse(HINTERNET h, LPVOID reserved) {
    BOOL ok = real_WinHttpReceiveResponse(h, reserved);
    if (!ok) return ok;
    EnterCriticalSection(&g_state_lock);
    ReqState *rs = request_for(h);
    if (rs && real_WinHttpQueryHeaders) {
        DWORD code = 0;
        DWORD size = sizeof(code);
        if (real_WinHttpQueryHeaders(h, WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                                     WINHTTP_HEADER_NAME_BY_INDEX, &code, &size, WINHTTP_NO_HEADER_INDEX)) {
            rs->status = (int)code;
        }
    }
    LeaveCriticalSection(&g_state_lock);
    return ok;
}

static BOOL WINAPI hook_WinHttpReadData(HINTERNET h, LPVOID buffer, DWORD len, LPDWORD read) {
    BOOL ok = real_WinHttpReadData(h, buffer, len, read);
    if (ok && read && *read > 0 && buffer) {
        EnterCriticalSection(&g_state_lock);
        ReqState *rs = request_for(h);
        if (rs) {
            rs->resp_total += *read;
            append_bytes(&rs->resp_body, &rs->resp_len, buffer, *read, g_max_body);
        }
        LeaveCriticalSection(&g_state_lock);
    }
    return ok;
}

static void finalize_request(ReqState *rs) {
    Record *rec = (Record *)calloc(1, sizeof(Record));
    if (!rec) return;
    strncpy(rec->method, rs->method, sizeof(rec->method) - 1);
    strncpy(rec->host, rs->host, sizeof(rec->host) - 1);
    strncpy(rec->path, rs->path, sizeof(rec->path) - 1);
    strncpy(rec->query, rs->query, sizeof(rec->query) - 1);
    strncpy(rec->uid, rs->uid, sizeof(rec->uid) - 1);
    strncpy(rec->ua, rs->ua, sizeof(rec->ua) - 1);
    rec->status = rs->status > 0 ? rs->status : 0;
    if (g_debug) log_line("finalize req_len=%zu resp_len=%zu resp_total=%zu", rs->req_len, rs->resp_len, rs->resp_total);
    rec->duration_ms = rs->start_ms ? now_ms() - rs->start_ms : 0;
    if (rs->req_body) {
        if (utf8_valid((const unsigned char *)rs->req_body, rs->req_len)) {
            rec->req_body = rs->req_body;
            rec->req_len = rs->req_len;
            rs->req_body = NULL;
        } else {
            rec->req_truncated = 1;
            strcpy(rec->note, "请求体非 UTF-8，未记录");
        }
    }
    if (rs->resp_body) {
        if (utf8_valid((const unsigned char *)rs->resp_body, rs->resp_len)) {
            rec->resp_body = rs->resp_body;
            rec->resp_len = rs->resp_len;
            rs->resp_body = NULL;
        } else {
            rec->resp_truncated = 1;
            strcat(rec->note, rec->note[0] ? "；响应体非 UTF-8，未记录" : "响应体非 UTF-8，未记录");
        }
    }
    if (rs->resp_total > rs->resp_len) rec->resp_truncated = 1;
    if (g_debug) log_line("transferred rec req=%p/%zu resp=%p/%zu", (void *)rec->req_body, rec->req_len, (void *)rec->resp_body, rec->resp_len);
    enqueue(rec);
}

static BOOL WINAPI hook_WinHttpCloseHandle(HINTERNET h) {
    ReqState *found = NULL;
    EnterCriticalSection(&g_state_lock);
    ReqState **pp = &g_requests;
    while (*pp) {
        if ((*pp)->handle == h) {
            found = *pp;
            *pp = found->next;
            found->next = NULL;
            break;
        }
        pp = &(*pp)->next;
    }
    HostState **hp = &g_hosts;
    while (*hp) {
        if ((*hp)->handle == h) {
            HostState *dead = *hp;
            *hp = dead->next;
            free(dead);
            continue;
        }
        hp = &(*hp)->next;
    }
    LeaveCriticalSection(&g_state_lock);
    if (found) {
        finalize_request(found);
        free(found->req_body);
        free(found->resp_body);
        free(found);
    }
    return real_WinHttpCloseHandle(h);
}

// ---------------------------------------------------------------------------
// libssl 抓包（libcurl）：SSL_write/SSL_read 上的 HTTP/1.1 解析
// ---------------------------------------------------------------------------

typedef struct SslConn {
    void *ssl;
    char req_buf[16384];
    size_t req_len;
    char resp_buf[16384];
    size_t resp_len;
    char method[16];
    char path[512];
    char query[512];
    char ua[256];
    char uid[64];
    char *pending_body;
    size_t pending_body_len;
    int pending;
    int opaque;
    uint64_t start_ms;
    struct SslConn *next;
} SslConn;

static SslConn *g_ssl_conns = NULL;

static SslConn *ssl_conn_for(void *ssl, int create) {
    EnterCriticalSection(&g_state_lock);
    for (SslConn *c = g_ssl_conns; c; c = c->next)
        if (c->ssl == ssl) { LeaveCriticalSection(&g_state_lock); return c; }
    SslConn *c = NULL;
    if (create) {
        c = (SslConn *)calloc(1, sizeof(SslConn));
        if (c) {
            c->ssl = ssl;
            c->next = g_ssl_conns;
            g_ssl_conns = c;
        }
    }
    LeaveCriticalSection(&g_state_lock);
    return c;
}

typedef int(SSL_write_t)(void *, const void *, int);
typedef int(SSL_read_t)(void *, void *, int);
static SSL_write_t *real_SSL_write = NULL;
static SSL_read_t *real_SSL_read = NULL;

// 返回 1 表示一个请求已完整解析（pending 就绪）
static int ssl_request_consume(SslConn *c) {
    if (g_debug) log_line("ssl-req len=%zu pending=%d", c->req_len, c->pending);
    if (c->pending) return 0;
    char *hdr_end = NULL;
    for (size_t i = 0; i + 3 < c->req_len; i++)
        if (memcmp(c->req_buf + i, "\r\n\r\n", 4) == 0) { hdr_end = c->req_buf + i; break; }
    if (!hdr_end) return 0;
    size_t body_off = (size_t)(hdr_end - c->req_buf) + 4;
    size_t content_length = 0;
    for (size_t i = 0; i + 15 < body_off; i++)
        if (_strnicmp(c->req_buf + i, "Content-Length:", 15) == 0) {
            content_length = (size_t)strtoul(c->req_buf + i + 15, NULL, 10);
            break;
        }
    if (c->req_len < body_off + content_length) return 0;
    // 解析请求行
    char line[1024];
    size_t line_len = (size_t)(strstr(c->req_buf, "\r\n") - c->req_buf);
    if (line_len >= sizeof(line)) return 0;
    memcpy(line, c->req_buf, line_len);
    line[line_len] = '\0';
    char method[16] = "GET", target[512] = "/";
    if (sscanf(line, "%15s %511s", method, target) < 2) return 0;
    strncpy(c->method, method, sizeof(c->method) - 1);
    char *q = strchr(target, '?');
    if (q) { *q = '\0'; strncpy(c->query, q + 1, sizeof(c->query) - 1); }
    strncpy(c->path, target, sizeof(c->path) - 1);
    // 头部字段
    const char *p = strstr(c->req_buf, "\r\n");
    while (p && p < hdr_end) {
        p += 2;
        const char *eol = strstr(p, "\r\n");
        if (!eol || eol > hdr_end) break;
        size_t n = (size_t)(eol - p);
        char hline[512];
        size_t take = n < sizeof(hline) - 1 ? n : sizeof(hline) - 1;
        memcpy(hline, p, take);
        hline[take] = '\0';
        char *colon = strchr(hline, ':');
        if (colon) {
            *colon = '\0';
            char *v = colon + 1;
            while (*v == ' ') v++;
            if (_stricmp(hline, "user-agent") == 0) strncpy(c->ua, v, sizeof(c->ua) - 1);
            else if (_stricmp(hline, "uid") == 0) strncpy(c->uid, v, sizeof(c->uid) - 1);
        }
        p = eol;
    }
    if (content_length > 0) {
        c->pending_body = (char *)malloc(content_length + 1);
        if (c->pending_body) {
            memcpy(c->pending_body, c->req_buf + body_off, content_length);
            c->pending_body[content_length] = '\0';
            c->pending_body_len = content_length;
        }
    }
    c->pending = 1;
    c->start_ms = now_ms();
    if (g_debug) log_line("ssl-req parsed %s %s clen=%zu body_off=%zu total=%zu", c->method, c->path, content_length, body_off, c->req_len);
    size_t consumed = body_off + content_length;
    size_t keep = c->req_len - consumed;
    if (keep > 0) memmove(c->req_buf, c->req_buf + consumed, keep);
    c->req_len = keep;
    return 1;
}

static void ssl_response_consume(SslConn *c) {
    if (g_debug) log_line("ssl-resp len=%zu pending=%d", c->resp_len, c->pending);
    if (!c->pending) return;
    char *hdr_end = NULL;
    for (size_t i = 0; i + 3 < c->resp_len; i++)
        if (memcmp(c->resp_buf + i, "\r\n\r\n", 4) == 0) { hdr_end = c->resp_buf + i; break; }
    if (!hdr_end) return;
    size_t body_off = (size_t)(hdr_end - c->resp_buf) + 4;
    int status = 0;
    if (sscanf(c->resp_buf, "HTTP/1.%*d %d", &status) != 1) return;
    int chunked = 0;
    for (size_t i = 0; i + 18 < body_off; i++)
        if (_strnicmp(c->resp_buf + i, "Transfer-Encoding:", 18) == 0 && _strnicmp(c->resp_buf + i + 18, " chunked", 8) == 0) chunked = 1;
    if (chunked) {
        c->opaque = 1;
        free(c->pending_body);
        c->pending_body = NULL;
        c->pending_body_len = 0;
        c->pending = 0;
        c->resp_len = 0;
        return;
    }
    size_t content_length = 0;
    for (size_t i = 0; i + 15 < body_off; i++)
        if (_strnicmp(c->resp_buf + i, "Content-Length:", 15) == 0) {
            content_length = (size_t)strtoul(c->resp_buf + i + 15, NULL, 10);
            break;
        }
    if (c->resp_len < body_off + content_length) return;
    Record *rec = (Record *)calloc(1, sizeof(Record));
    if (rec) {
        strncpy(rec->method, c->method, sizeof(rec->method) - 1);
        strncpy(rec->path, c->path, sizeof(rec->path) - 1);
        strncpy(rec->query, c->query, sizeof(rec->query) - 1);
        strncpy(rec->uid, c->uid, sizeof(rec->uid) - 1);
        strncpy(rec->ua, c->ua, sizeof(rec->ua) - 1);
        rec->status = status;
        rec->duration_ms = c->start_ms ? now_ms() - c->start_ms : 0;
        if (c->pending_body && c->pending_body_len) {
            if (utf8_valid((const unsigned char *)c->pending_body, c->pending_body_len)) {
                rec->req_body = c->pending_body;
                rec->req_len = c->pending_body_len;
                c->pending_body = NULL;
            } else {
                rec->req_truncated = 1;
                strcpy(rec->note, "请求体非 UTF-8，未记录");
            }
        }
        if (content_length && content_length <= (size_t)g_max_body) {
            char *body = (char *)malloc(content_length + 1);
            if (body) {
                memcpy(body, c->resp_buf + body_off, content_length);
                body[content_length] = '\0';
                if (utf8_valid((const unsigned char *)body, content_length)) {
                    rec->resp_body = body;
                    rec->resp_len = content_length;
                } else {
                    free(body);
                    strcat(rec->note, rec->note[0] ? "；响应体非 UTF-8，未记录" : "响应体非 UTF-8，未记录");
                    rec->resp_truncated = 1;
                }
            }
        } else if (content_length > (size_t)g_max_body) {
            rec->resp_truncated = 1;
        }
        enqueue(rec);
    }
    free(c->pending_body);
    c->pending_body = NULL;
    c->pending_body_len = 0;
    c->pending = 0;
    size_t consumed = body_off + content_length;
    size_t keep = c->resp_len > consumed ? c->resp_len - consumed : 0;
    if (keep > 0) memmove(c->resp_buf, c->resp_buf + consumed, keep);
    c->resp_len = keep;
}

static int my_SSL_write(void *ssl, const void *buf, int num) {
    if (g_debug) log_line("ssl-hook-enter write n=%d", num);
    int ret = real_SSL_write(ssl, buf, num);
    if (ret > 0) {
        SslConn *c = ssl_conn_for(ssl, 1);
        if (c && !c->opaque) {
            if (c->req_len + (size_t)ret >= sizeof(c->req_buf)) {
                c->opaque = 1;
            } else {
                memcpy(c->req_buf + c->req_len, buf, (size_t)ret);
                c->req_len += (size_t)ret;
                ssl_request_consume(c);
            }
        }
    }
    return ret;
}

static int my_SSL_read(void *ssl, void *buf, int num) {
    if (g_debug) log_line("ssl-hook-enter read n=%d", num);
    int ret = real_SSL_read(ssl, buf, num);
    if (ret > 0) {
        SslConn *c = ssl_conn_for(ssl, 1);
        if (c && c->pending) {
            size_t n = (size_t)ret;
            if (c->resp_len + n >= sizeof(c->resp_buf)) {
                c->opaque = 1;
                c->pending = 0;
                c->resp_len = 0;
                free(c->pending_body);
                c->pending_body = NULL;
            } else {
                memcpy(c->resp_buf + c->resp_len, buf, n);
                c->resp_len += n;
                ssl_response_consume(c);
            }
        }
    }
    return ret;
}

// ---------------------------------------------------------------------------
// IAT 打补丁
// ---------------------------------------------------------------------------

static HMODULE g_patched[MAX_TRACKED];
static int g_patched_count = 0;

static int already_patched(HMODULE mod) {
    for (int i = 0; i < g_patched_count; i++)
        if (g_patched[i] == mod) return 1;
    return 0;
}

static void patch_iat_entry(IMAGE_THUNK_DATA *entry, void *replacement) {
    if (!entry || !entry->u1.Function) return;
    void **slot = (void **)&entry->u1.Function;
    DWORD old = 0;
    if (VirtualProtect(slot, sizeof(void *), PAGE_READWRITE, &old)) {
        *slot = replacement;
        VirtualProtect(slot, sizeof(void *), old, &old);
    } else if (g_debug) {
        log_line("patch-failed slot=%p err=%lu", (void *)slot, (unsigned long)GetLastError());
    }
}

static const char *mod_base_name(HMODULE mod) {
    static char buf[64];
    if (GetModuleFileNameA(mod, buf, sizeof(buf)) == 0) return "?";
    const char *s = strrchr(buf, '\\\\');
    return s ? s + 1 : buf;
}


static void patch_module(HMODULE mod) {
    IMAGE_DOS_HEADER *dos = (IMAGE_DOS_HEADER *)mod;
    if (dos->e_magic != IMAGE_DOS_SIGNATURE) return;
    IMAGE_NT_HEADERS *nt = (IMAGE_NT_HEADERS *)((char *)mod + dos->e_lfanew);
    if (nt->Signature != IMAGE_NT_SIGNATURE) return;
    IMAGE_DATA_DIRECTORY dir = nt->OptionalHeader.DataDirectory[IMAGE_DIRECTORY_ENTRY_IMPORT];
    if (!dir.VirtualAddress || !dir.Size) return;
    IMAGE_IMPORT_DESCRIPTOR *imp = (IMAGE_IMPORT_DESCRIPTOR *)((char *)mod + dir.VirtualAddress);
    for (; imp->Name; imp++) {
        const char *dll = (const char *)mod + imp->Name;
        int is_winhttp = _stricmp(dll, "winhttp.dll") == 0;
        int is_libssl = _stricmp(dll, "libssl-1_1-x64.dll") == 0;
        if (g_debug && (is_winhttp || is_libssl)) log_line("patch module=%s dll=%s iat=%p", mod_base_name(mod), dll, (void *)imp->FirstThunk);
        if (!is_winhttp && !is_libssl) continue;
        IMAGE_THUNK_DATA *orig = (IMAGE_THUNK_DATA *)((char *)mod + imp->OriginalFirstThunk);
        IMAGE_THUNK_DATA *iat = (IMAGE_THUNK_DATA *)((char *)mod + imp->FirstThunk);
        if (!orig) continue;
        for (; orig->u1.AddressOfData; orig++, iat++) {
            if (IMAGE_SNAP_BY_ORDINAL(orig->u1.Ordinal)) continue;
            IMAGE_IMPORT_BY_NAME *name = (IMAGE_IMPORT_BY_NAME *)((char *)mod + orig->u1.AddressOfData);
            const char *fn = (const char *)name->Name;
            if (is_winhttp) {
#define PATCH_FN(NAME, TYPE, VAR, HOOK)                                    \
    if (strcmp(fn, #NAME) == 0) {                                          \
        if (!VAR) VAR = (TYPE)iat->u1.Function;                            \
        patch_iat_entry(iat, HOOK);                                        \
        continue;                                                          \
    }
                PATCH_FN(WinHttpOpen, WinHttpOpen_t, real_WinHttpOpen, hook_WinHttpOpen)
                PATCH_FN(WinHttpConnect, WinHttpConnect_t, real_WinHttpConnect, hook_WinHttpConnect)
                PATCH_FN(WinHttpOpenRequest, WinHttpOpenRequest_t, real_WinHttpOpenRequest, hook_WinHttpOpenRequest)
                PATCH_FN(WinHttpSendRequest, WinHttpSendRequest_t, real_WinHttpSendRequest, hook_WinHttpSendRequest)
                PATCH_FN(WinHttpWriteData, WinHttpWriteData_t, real_WinHttpWriteData, hook_WinHttpWriteData)
                PATCH_FN(WinHttpReceiveResponse, WinHttpReceiveResponse_t, real_WinHttpReceiveResponse, hook_WinHttpReceiveResponse)
                PATCH_FN(WinHttpReadData, WinHttpReadData_t, real_WinHttpReadData, hook_WinHttpReadData)
                PATCH_FN(WinHttpCloseHandle, WinHttpCloseHandle_t, real_WinHttpCloseHandle, hook_WinHttpCloseHandle)
                PATCH_FN(WinHttpAddRequestHeaders, WinHttpAddRequestHeaders_t, real_WinHttpAddRequestHeaders, hook_WinHttpAddRequestHeaders)
                PATCH_FN(WinHttpQueryHeaders, WinHttpQueryHeaders_t, real_WinHttpQueryHeaders, hook_WinHttpQueryHeaders)
#undef PATCH_FN
            } else {
                if (strcmp(fn, "SSL_write") == 0) {
                    if (!real_SSL_write) real_SSL_write = (SSL_write_t *)iat->u1.Function;
                    patch_iat_entry(iat, my_SSL_write);
                } else if (strcmp(fn, "SSL_read") == 0) {
                    if (!real_SSL_read) real_SSL_read = (SSL_read_t *)iat->u1.Function;
                    patch_iat_entry(iat, my_SSL_read);
                }
            }
        }
    }
}

static DWORD WINAPI patch_thread(LPVOID param) {
    HMODULE self_module = (HMODULE)(uintptr_t)param;
    for (;;) {
        HANDLE snap = CreateToolhelp32Snapshot(TH32CS_SNAPMODULE, GetCurrentProcessId());
        if (snap != INVALID_HANDLE_VALUE) {
            MODULEENTRY32W me;
            me.dwSize = sizeof(me);
            if (Module32FirstW(snap, &me)) {
                do {
                    HMODULE mod = me.hModule;
                    if (mod && mod != self_module && !already_patched(mod)) {
                        patch_module(mod);
                        if (g_patched_count < MAX_TRACKED) g_patched[g_patched_count++] = mod;
                    }
                } while (Module32NextW(snap, &me));
            }
            CloseHandle(snap);
        }
        Sleep(300);
    }
    return 0;
}

// ---------------------------------------------------------------------------
// 初始化
// ---------------------------------------------------------------------------

static void start_capture(HMODULE self) {
    if (g_started) return;
    g_started = 1;
    load_config(self);
    if (!g_enabled) {
        log_line("capture disabled by config");
        return;
    }
    InitializeCriticalSection(&g_q_lock);
    InitializeCriticalSection(&g_state_lock);
    g_q_event = CreateEventW(NULL, FALSE, FALSE, NULL);
    if (!g_q_event) { log_line("CreateEvent failed"); return; }
    DWORD tid = 0;
    HANDLE relay = CreateThread(NULL, 0, relay_thread, NULL, 0, &tid);
    if (relay) CloseHandle(relay);
    HANDLE patcher = CreateThread(NULL, 0, patch_thread, (LPVOID)(uintptr_t)self, 0, &tid);
    if (patcher) CloseHandle(patcher);
    log_line("capture started: source=%s -> %s:%d%s", g_source, g_ingest_host, g_ingest_port, g_ingest_path);
}

BOOL WINAPI DllMain(HINSTANCE inst, DWORD reason, LPVOID reserved) {
    (void)reserved;
    if (reason == DLL_PROCESS_ATTACH) {
        DisableThreadLibraryCalls(inst);
        log_line("proxy attach");
        start_capture((HMODULE)inst);
    } else if (reason == DLL_PROCESS_DETACH) {
        log_line("proxy detach");
    }
    return TRUE;
}
