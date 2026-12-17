-- PC window geometry only; do not overwrite the game's saved graphics settings.
local W={}
W.settings={
  {type='action',key='smaller',label='缩小窗口（保持当前比例）',button='−15%'},
  {type='action',key='larger',label='放大窗口（保持当前比例）',button='+15%'},
  {type='action',key='fit',label='适应屏幕（保持当前比例）',button='适应'},
  {type='action',key='custom',label='应用剪贴板宽高，例如 1280x720',button='应用'},
  {type='action',key='restore',label='恢复本次启动调整前的窗口大小',button='恢复'},
}
local function dimension(v)
  return type(v)=='number' and v>=1 and v<=32768 and v%1==0 and v or nil
end
local function desktop(U)
  local ok,res=pcall(function() return U.Screen.currentResolution end)
  local w,h=ok and res and dimension(res.width),ok and res and dimension(res.height)
  if w and h then return w,h end
  local d=U.Display and U.Display.main
  return d and dimension(d.systemWidth),d and dimension(d.systemHeight)
end
local function status(w,h)
  return string.format('%d × %d',w,h)
end
function W.update(state,now)
  local p=state.pending
  if not p then return false end
  local screen=CS.UnityEngine.Screen
  if screen.fullScreen==false and screen.width==p.w and screen.height==p.h then
    state.message='已调整为 '..status(p.w,p.h)
    state.pending=nil
    if p.restore then state.original=nil end
    return true
  end
  if now>=p.deadline or screen.fullScreen==true then
    state.message='游戏未确认请求的窗口大小；没有重试'
    state.pending=nil
    return true
  end
  return false
end
function W.status(state)
  local screen=CS.UnityEngine.Screen
  if screen.fullScreen==true then return '全屏模式。请在游戏设置中切换到窗口模式。' end
  local w,h=dimension(screen.width),dimension(screen.height)
  if not w or not h then return '等待游戏窗口就绪' end
  if state.pending then return '当前 '..status(w,h)..'，正在调整到 '..status(state.pending.w,state.pending.h) end
  return '当前窗口 '..status(w,h)
end
function W.action(state,key,now)
  local U=CS.UnityEngine
  local screen=U.Screen
  W.update(state,now)
  if state.pending then return nil,'请等待上一次窗口调整完成' end
  if screen.fullScreen~=false then return nil,'请先在游戏设置中切换到窗口模式' end
  local w,h=dimension(screen.width),dimension(screen.height)
  if not w or not h then return nil,'无法读取当前窗口宽高' end
  local dw,dh=desktop(U)
  if not dw or not dh then return nil,'无法确认显示器大小，未调整窗口' end
  local maxW,maxH=dw-64,dh-96
  local minW,minH=640,360
  local x,y
  if key=='custom' then
    local clip=U.GUIUtility.systemCopyBuffer
    if type(clip)=='string' and #clip<=64 then
      local a,b=clip:gsub('×','x'):match('^%s*(%d+)%s*[xX]%s*(%d+)%s*$')
      x,y=dimension(tonumber(a)),dimension(tonumber(b))
    end
    if not x or not y then return nil,'请先复制宽x高，例如 1280x720' end
  elseif key=='restore' then
    if not state.original then return nil,'本次还未调整过窗口' end
    x,y=state.original.w,state.original.h
    maxW,maxH=dw,dh; minW,minH=1,1
  elseif key=='smaller' or key=='larger' or key=='fit' then
    local requested=key=='smaller' and .85 or key=='larger' and 1.15 or math.huge
    local low,high=math.max(minW/w,minH/h),math.min(maxW/w,maxH/h)
    if low>high then return nil,'当前宽高比无法放进显示器，请输入自定义宽高' end
    local factor=math.max(low,math.min(high,requested))
    x,y=math.floor(w*factor+.5),math.floor(h*factor+.5)
  else return nil,'未知窗口操作' end
  if x<minW or y<minH or x>maxW or y>maxH then
    return nil,'目标窗口超出可用范围（'..status(minW,minH)..' 至 '..status(maxW,maxH)..'）'
  end
  if key=='smaller' and (x>w or y>h) then return nil,'当前窗口已达到最小范围' end
  if key=='larger' and (x<w or y<h) then return nil,'当前窗口已接近显示器边界，请使用适应屏幕' end
  if x==w and y==h then return '窗口已是 '..status(w,h) end
  -- The stock Unity operation is deferred until the frame finishes.
  screen.SetResolution(x,y,false)
  state.original=state.original or {w=w,h=h}
  state.pending={w=x,h=y,deadline=now+4,restore=key=='restore'}
  state.message='正在调整到 '..status(x,y)
  return state.message
end
DTNEXT_UI_WINDOW=W
