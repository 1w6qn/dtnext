-- Close only the currently attached Unity game; never send an OS kill command.
local B,S=DTNEXT_BATTLE,DTNEXT_MAA_MALL
local D={}
local get=B.get
local packages={
  ['com.hypergryph.arknights']='Official',['com.hypergryph.arknights.bilibili']='Bilibili',
  ['com.YoStarEN.Arknights']='YoStarEN',['com.YoStarJP.Arknights']='YoStarJP',
  ['com.YoStarKR.Arknights']='YoStarKR',['tw.txwy.and.arknights']='txwy',
}
local function fail(msg) error(msg,0) end
local function target()
  local U=CS.UnityEngine
  local A=U.Application
  if get(A,'isEditor')~=false or type(get(A,'Quit'))~='function' then fail('不是可安全关闭的游戏客户端') end
  local platform=get(A,'platform')
  local id=get(A,'identifier')
  local kind
  if platform~=nil and platform==get(U.RuntimePlatform,'Android') then kind=packages[id]
  elseif platform~=nil and platform==get(U.RuntimePlatform,'WindowsPlayer')
    and get(A,'companyName')=='HyperGryph' and get(A,'productName')=='Arknights' then
    kind=(type(id)=='string' and id~='' and packages[id]) or 'Official'
  end
  if not kind then fail('无法确认已连接客户端类型') end
  return A,kind,id
end
local function ready(client)
  local a,kind,id=target()
  if client~=kind then fail('已连接客户端是 '..kind..'，拒绝关闭其他版本') end
  local P=CS.Torappu.UI.UIPageController
  local page=get(P,'activePage')
  if get(P,'activePageName')~='home' or get(P,'isTransiting')~=false or not B.alive(page)
      or page:IsInitialState()~=true or page:IsStateTransiting()~=false or S.blocked() then
    fail('请先返回稳定的游戏主页，关闭弹窗并等当前操作结束')
  end
  local args=page:GetArguments()
  if args and get(args,'isPreview')~=false then fail('请先退出预览主页') end
  return a,kind,id,page
end
function D.client() local _,kind=target(); return kind end
function D.view(j)
  if not j then return {status='idle'} end
  return {status=j.status,client_type=j.client,message=j.message,requested=j.requested==true}
end
function D.busy(j) return j and j.status=='queued' end
function D.stop(j)
  if D.busy(j) then j.status='stopped';j.message='已取消，未请求关闭游戏' end
end
function D.start(prev,client,enabled,confirm)
  if not enabled or not client or client=='' then
    return {status='skipped',message='关停未启用或未指定客户端，已跳过'}
  end
  if D.busy(prev) or (prev and prev.requested) then fail('已有退出请求；不会重复调用原生关停') end
  local _,kind,id,page=ready(client)
  if not confirm then
    return {status='preview',client=kind,message='已核对客户端；尚未请求退出'}
  end
  return {status='queued',client=kind,id=id,page=page,due=B.clock()+2,expires=B.clock()+10,
    message='原生关停已排程，仍可取消'}
end
function D.tick(j)
  if not j then return end
  local now=B.clock()
  if j.status=='requested' and now>=j.deadline then
    j.status='unconfirmed'; j.message='客户端仍在运行；退出未获确认，请在游戏内查看，不再重试'
  end
  if not D.busy(j) then return end
  if now>=j.expires then j.status='error';j.message='关停排程已过期，未请求退出';return end
  -- Cancel permanently if the user leaves the original safe context during the delay.
  local ok,a,_,id,page=pcall(ready,j.client)
  if not ok or id~=j.id or page~=j.page then
    j.status='error'; j.message=ok and '主页或客户端已变化，未请求退出' or tostring(a)
    return
  end
  if now<j.due then return end
  j.requested=true
  j.status='requested'
  j.message='已调用 Unity 原生退出；未确认进程结束'
  j.deadline=now+10
  local succeeded,err=pcall(function() a.Quit(0) end)
  if not succeeded then j.status='unconfirmed';j.message='原生退出未获确认，不再重试：'..tostring(err) end
end
DTNEXT_MAA_CLOSE=D
return 'MAA native CloseDown'
