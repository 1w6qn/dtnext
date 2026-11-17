// 动态插件示例：编译成 hello_plugin.dll 放进插件目录即可被桥加载。
//
// 约定见 tools/il2cpp-bridge/README.md「插件系统」：
//   const char *il2cpp_plugin_name(void);            // 可选
//   int il2cpp_plugin_init(const PluginApi *api);    // 必须，0 表示成功
//   void il2cpp_plugin_shutdown(void);               // 可选
//
// PluginApi 是版本化的 C 结构体，字段顺序与 Rust 侧的 repr(C) 一致；
// 版本不符（或字段不认识的更高版本）应当拒绝初始化。

#include <windows.h>

struct PluginApi {
    unsigned int version;
    void (*log)(const char *text);
    void (*emit)(const char *plugin, const char *kind, const char *text);
};

static const struct PluginApi *g_api;

__declspec(dllexport) const char *il2cpp_plugin_name(void) {
    return "hello-plugin";
}

__declspec(dllexport) int il2cpp_plugin_init(const struct PluginApi *api) {
    if (!api || api->version < 1 || !api->log || !api->emit) {
        return -1;
    }
    g_api = api;
    api->log("hello-plugin: init");
    api->emit("hello-plugin", "status", "动态插件已加载");
    return 0;
}

__declspec(dllexport) void il2cpp_plugin_shutdown(void) {
    if (g_api && g_api->log) {
        g_api->log("hello-plugin: shutdown");
    }
}
