-- Lua 插件：unity-log
--
-- hook `UnityEngine.Application.CallLogCallback(string logString, string stackTrace,
-- UnityEngine.LogType type, bool invokedOnMainThread)`，把游戏日志实时转成桥事件
-- （叠加层会显示，`events --plugin unity-log` 也能读）。
--
-- 依赖桥提供的 `dtnext` API：
--   dtnext.trace_hook(ns, cls, method, argc, call_original, cb) -> code|nil
--       字符串参数在原生回调现场复制为 Lua 字符串；其他托管引用在消费前用 GCHandle 保活。
--       这里前两个参数为字符串，第三个为 LogType 枚举值。
--   dtnext.string(value) -> string|nil  接受已复制字符串或受保护的 Il2CppString 指针
--   dtnext.emit(plugin, kind, text)      发一条事件
--
-- 这个插件是「重写前 Rust 内置 unity-log」的 Lua 版本：hook 仍然装在原生入口上
-- （Application 没有 `__Hotfix0_*` 字段，不能用 xlua.hotfix），但解码/分级/上报
-- 全部由 Lua 完成，改行为不需要重新编译桥。

DTNEXT_PLUGINS = DTNEXT_PLUGINS or {}
local previous=DTNEXT_PLUGINS['unity-log']
if previous and previous.disable then previous:disable() end
local M = {
  enabled = false,
  level = 'warning',
  name = "unity-log",
  installed = false,
  count = 0,
  error = nil,
}

-- UnityEngine.LogType: 0 Error, 1 Assert, 2 Warning, 3 Log, 4 Exception
local KIND_BY_TYPE = {
  [0] = "error",
  [1] = "error",
  [2] = "warning",
  [3] = "log",
  [4] = "error",
}

local function emit(kind, text)
  pcall(dtnext.emit, "unity-log", kind, text)
end

local function on_log(log_string, stack_trace, log_type, _invoked_on_main_thread)
  if not M.enabled then return end
  if M.level~='info' and log_type==3 then return end
  if M.level=='error' and log_type==2 then return end
  local ok, text = pcall(dtnext.string, log_string)
  if not ok or text == nil then
    text = "(无法读取日志字符串)"
  end
  local kind = KIND_BY_TYPE[log_type] or "log"
  M.count = M.count + 1
  emit(kind, text)

  -- error / warning 把堆栈压成一行附在后面，别的级别只保留正文，避免刷屏。
  if (kind == "error" or kind == "warning") and stack_trace ~= nil and stack_trace ~= 0 then
    local ok_stack, stack = pcall(dtnext.string, stack_trace)
    if ok_stack and stack ~= nil and #stack > 0 then
      emit(kind, "  " .. stack:gsub("%s+", " "))
    end
  end
end

function M:init()
  if M.installed then
    return
  end
  local config = DTNEXT_CONFIG or {}
  local call_original = not config.skipOriginal
  local ok, code = pcall(
    dtnext.trace_hook,
    "UnityEngine",
    "Application",
    "CallLogCallback",
    4,
    call_original,
    on_log
  )
  if ok and code ~= nil then
    M.installed = true
    M.code = code
    M.error = nil
    emit("status", string.format("Lua 插件已 hook UnityEngine.Application.CallLogCallback（0x%x）", code))
  else
    M.error = tostring(code)
    emit("error", "CallLogCallback hook 安装失败：" .. M.error)
  end
end
function M:configure(config) M.level=config.level or 'warning' end
function M:enable()
  M.enabled=true; M:init()
  if not M.installed then M.enabled=false; error(M.error or '日志 hook 安装失败') end
end
function M:disable()
  if M.code and dtnext.trace_unhook then
    local ok,err=dtnext.trace_unhook(M.code)
    if ok==nil then error(err or '日志 hook 卸载失败') end
  end
  M.enabled=false; M.installed=false; M.code=nil
end

function M:status()
  return { installed = M.installed, count = M.count, error = M.error }
end

DTNEXT_PLUGINS = DTNEXT_PLUGINS or {}
DTNEXT_PLUGINS["unity-log"] = M
if DTNEXT_MANAGER then DTNEXT_MANAGER:Apply(M.name) else M:enable() end
return M
