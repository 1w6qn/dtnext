// d3dcompiler_47.dll 代理：转发 29 个导出（见 d3dcompiler_47.def，指向同目录的
// d3dcompiler_47_orig.dll），并在进程加载时顺带把同目录的 il2cpp_bridge.dll 载入，
// 让桥的 DllMain 在真实游戏进程里起线程 attach + 命名管道服务。
//
// 只用于「自己的测试环境 + 自己的客户端」；改动游戏目录前先备份原 DLL。
// 构建见 build.ps1；安装/还原见 install.ps1 / uninstall.ps1。

#include <windows.h>

static void log_line(const char *text) {
    char path[MAX_PATH];
    DWORD n = GetEnvironmentVariableA("TEMP", path, MAX_PATH);
    if (n == 0 || n >= MAX_PATH - 32) return;
    lstrcatA(path, "\\dtnext-il2cpp-loader.log");
    HANDLE file = CreateFileA(path, FILE_APPEND_DATA, FILE_SHARE_READ | FILE_SHARE_WRITE,
                              NULL, OPEN_ALWAYS, FILE_ATTRIBUTE_NORMAL, NULL);
    if (file == INVALID_HANDLE_VALUE) return;
    DWORD written = 0;
    WriteFile(file, text, (DWORD)lstrlenA(text), &written, NULL);
    WriteFile(file, "\r\n", 2, &written, NULL);
    CloseHandle(file);
}

static void log_pointer(const char *prefix, HMODULE value) {
    char text[160];
    wsprintfA(text, "%s%p", prefix, (void *)value);
    log_line(text);
}

static void load_bridge(HMODULE self) {
    char path[MAX_PATH];
    DWORD len = GetModuleFileNameA(self, path, MAX_PATH);
    if (len == 0 || len >= MAX_PATH) {
        log_line("loader: GetModuleFileName 失败");
        return;
    }
    char *slash = NULL;
    for (char *p = path; *p; ++p) {
        if (*p == '\\') slash = p;
    }
    if (!slash) {
        log_line("loader: 找不到模块目录");
        return;
    }
    lstrcpyA(slash + 1, "il2cpp_bridge.dll");

    HMODULE bridge = LoadLibraryA(path);
    if (bridge) {
        log_line("loader: il2cpp_bridge.dll 已加载");
        log_pointer("loader: bridge module = ", bridge);
        // 桥的 DllMain 会自己起线程 attach + serve；这里也调一次导出的启动入口，
        // 覆盖 DllMain 里被加载器串行化（loader lock）卡住的情况。
        typedef void (*start_fn)(void);
        start_fn start = (start_fn)GetProcAddress(bridge, "il2cpp_bridge_start");
        if (start) {
            start();
            log_line("loader: il2cpp_bridge_start() 已调用");
        } else {
            log_line("loader: 找不到 il2cpp_bridge_start 导出");
        }
    } else {
        char text[160];
        wsprintfA(text, "loader: LoadLibrary 失败，error=%lu", GetLastError());
        log_line(text);
    }
}

BOOL WINAPI DllMain(HINSTANCE instance, DWORD reason, LPVOID reserved) {
    (void)reserved;
    if (reason == DLL_PROCESS_ATTACH) {
        DisableThreadLibraryCalls(instance);
        log_line("loader: d3dcompiler_47 proxy attach");
        // 不要在 loader lock 里做重活：开一个线程去加载桥。
        HANDLE thread = CreateThread(NULL, 0, (LPTHREAD_START_ROUTINE)load_bridge, instance, 0, NULL);
        if (thread) {
            CloseHandle(thread);
        } else {
            log_line("loader: CreateThread 失败");
        }
    }
    return TRUE;
}
