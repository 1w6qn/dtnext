# AIRL 只读诊断包

在 DoctorateNext 仓库根目录运行：

~~~powershell
$bridge = '.\target\debug\il2cpp-bridge.exe'
$package = '.\tools\il2cpp\bridge\lua\plugins\local-airl-probe'
& $bridge plugin-check $package
& $bridge plugin-reload local-airl-probe --package $package
~~~

首次或包摘要变化时，在游戏设置 → 工具 → 本地插件核对摘要与权限；允许后 5 分钟内重发相同重载命令。

在插件管理界面的本地插件面板查看 **AIRL diagnostics**。也可用 `il2cpp-bridge events --plugin local-airl-probe` 读诊断事件；再次 reload 会重新采样，`plugin-unload local-airl-probe` 可卸载。

检查五个顶层 AIRL 类型、五个 Bridge 方法签名、六个操作字段类型、六个热修复委托是否绑定，以及 Unity 当前能否按名加载两个 AIRL 场景（另以 splash 作对照）。不调用 AIRL 的启动、采样、推进或切场景方法，也不联网、不读帐号或战斗数据。命中某个方法、绑定热修复或找到场景，不等于完整 AIRL 战斗可运行。

有些发行版未暴露只读场景查询 API。面板遇到这种情况显示 unknown，不会误报为没有场景，也不会尝试载入来验证。可离线再对照同一版本的 BuildSettings 和资源清单。

[战斗控制函数还原](../../../../../../docs/research/airl-bridge.md)记录了公开入口与私有推进方法的区别、动作映射、采样和结算路径。
