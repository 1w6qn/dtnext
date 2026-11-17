// 代理 DLL 骨架：以 d3dcompiler_47.dll 的身份加载进官方客户端进程。
// 导出转发在 d3dcompiler_47.def 里指向同目录 d3dcompiler_47_orig.dll；
// 本文件只负责进程内初始化与日志（抓包逻辑在 proxy.c 中扩展）。
// 仅用于本机调试与协议研究，运行前请自行评估反作弊与账号风险。

#include <windows.h>
#include <stdarg.h>
#include <stdio.h>

static void log_line(const char *fmt, ...) {
    wchar_t path[MAX_PATH];
    DWORD n = GetEnvironmentVariableW(L"TEMP", path, MAX_PATH - 32);
    if (n == 0 || n >= MAX_PATH - 32) return;
    wcscat_s(path, MAX_PATH, L"\\dtnext-client-capture.log");
    FILE *f = NULL;
    if (_wfopen_s(&f, path, L"a") != 0 || f == NULL) return;
    SYSTEMTIME st;
    GetLocalTime(&st);
    fprintf(f, "%04d-%02d-%02d %02d:%02d:%02d.%03d pid=%lu ", st.wYear, st.wMonth,
            st.wDay, st.wHour, st.wMinute, st.wSecond, st.wMilliseconds,
            (unsigned long)GetCurrentProcessId());
    va_list ap;
    va_start(ap, fmt);
    vfprintf(f, fmt, ap);
    va_end(ap);
    fputc('\n', f);
    fclose(f);
}

BOOL WINAPI DllMain(HINSTANCE inst, DWORD reason, LPVOID reserved) {
    (void)reserved;
    if (reason == DLL_PROCESS_ATTACH) {
        DisableThreadLibraryCalls(inst);
        log_line("proxy attach module=%p", (void *)inst);
    } else if (reason == DLL_PROCESS_DETACH) {
        log_line("proxy detach");
    }
    return TRUE;
}
