-- Share modules within one generation. Publish only the entry points the native bridge calls.
local game=_G
local previous=rawget(game,'DTNEXT_RUNTIME')
if previous then previous.close() end
local runtime={}
local exports={'DTNEXT_MANAGER','DTNEXT_UPDATE','DTNEXT_FRAME','DTNEXT_EVERY_FRAME',
  'DTNEXT_AUTOMATION_CALL','DTNEXT_OVERLAY'}
runtime._G=runtime
setmetatable(runtime,{__index=game})

function runtime.publish()
  local manager=assert(rawget(runtime,'DTNEXT_MANAGER'),'插件管理器未加载')
  assert(manager.Shutdown and runtime.DTNEXT_MANAGER_READY==1,'插件管理器未就绪')
  for _,name in ipairs(exports) do game[name]=rawget(runtime,name) end
  game.DTNEXT_MANAGER_READY=1
end

function runtime.close()
  local manager=rawget(runtime,'DTNEXT_MANAGER')
  if manager and manager.Shutdown then
    local ok,err=manager:Shutdown()
    if not ok then error(err,0) end
  elseif manager and manager:HasInstances() then
    error('插件管理器不可用',0)
  end
  local overlay=rawget(runtime,'DTNEXT_OVERLAY')
  if overlay then overlay:Destroy() end
  if game.DTNEXT_RUNTIME==runtime then
    game.DTNEXT_MANAGER_READY=0
    for _,name in ipairs(exports) do
      if game[name]==rawget(runtime,name) then game[name]=nil end
    end
    game.DTNEXT_RUNTIME=nil
  end
end
game.DTNEXT_RUNTIME=runtime
