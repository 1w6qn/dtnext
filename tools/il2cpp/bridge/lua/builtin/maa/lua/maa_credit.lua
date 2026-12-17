-- Claim yesterday's credit and follow the game's own next-friend route.
local B,S=DTNEXT_BATTLE,DTNEXT_MAA_MALL
local M={}
local get=B.get
local function fail(s) error(s,0) end
local function count(v,max)
  local n=tonumber(v)
  if n and n>=0 and n<=max and n==math.floor(n) then return n end
end
local function uid(v) return type(v)=='string' and v~='' and v or nil end
local function shown(o)
  return B.alive(o) and get(get(o,'gameObject'),'activeInHierarchy')==true
end
local function floatState(kind)
  local F=CS.Torappu.Building.UI.Float
  B.privateAccess(F.BuildingFloatState); B.privateAccess(F[kind])
  local list=CS.UnityEngine.Object.FindObjectsOfType(typeof(F[kind]))
  local n=count(get(list,'Length'),32)
  if not n then fail('无法核实原生基建界面') end
  local found
  for i=0,n-1 do
    local o=get(list,i)
    if shown(o) and get(o,'isStateActive')==true then
      if found then fail('出现多个原生基建面板') end
      found=o
    end
  end
  return found
end
local function reward(root)
  local data=get(get(root,'social'),'yesterdayReward')
  return get(data,'canReceive')
end
local function scene()
  local f=get(CS.Torappu.GameFlowController,'currentSceneBundle')
  return get(f,'param')
end
local function ready()
  return get(CS.Torappu.UI.UIPageController,'isTransiting')==false and not S.blocked()
end
local function pending(j) return j and j.status=='running' end
M.pending=pending
function M.stop(j)
  if pending(j) then j.status='stopped'; j.message='已停止；已发出的原生操作不会撤回' end
end
function M.view(j)
  if not j then return {status='idle'} end
  return {status=j.status,mode=j.mode,message=j.message,total=j.total,processed=#j.rows,
    rows=j.rows,gained=j.gained,awaiting=j.awaiting==true}
end
local function complete(j,s)
  j.status='completed'; j.message=s; j.awaiting=false; j.owner=nil
end
local function friends()
  local U=CS.Torappu.UI
  local C=U.Friend.FriendPage
  B.privateAccess(C)
  local p=get(U.UIPageController,'activePage')
  if not shown(p) or p:GetType().FullName~='Torappu.UI.Friend.FriendPage' or get(p,'isVisitBuildingUnlocked')~=true then
    fail('请打开已解锁基建访问的好友列表')
  end
  local model=get(get(get(p,'_stateBean'),'friendListProperty'),'Value')
  local list=get(model,'myFriendsIdList')
  local n=count(get(list,'Count'),512)
  if not n then fail('原生好友名单尚未就绪') end
  local rows,map=B.array(),{}
  for i=0,n-1 do
    local f=get(list,i)
    local id=uid(get(f,'uid'))
    local visited=get(f,'recentVisited')
    if not id or type(visited)~='boolean' or map[id] then fail('原生好友名单不完整') end
    map[id]={friendId=id,visited=visited}
    rows[#rows+1]=map[id]
  end
  return p,rows,map
end
function M.friends()
  local _,rows=friends()
  return {rows=rows}
end
function M.start(mode,opts,prior)
  if not ready() then fail('请关闭游戏弹窗并等待页面切换完成') end
  local account,points,root=S.session()
  local j={mode=mode,status='running',account=account,gained=0,rows=B.array(),deadline=B.clock()+12,seen={}}
  if prior and prior.account==account and prior.awaiting then
    if prior.mode=='claim' and reward(root)~=false then fail('上次信用领取未确认；不会重复提交') end
    if prior.mode=='visit' then
      local param=scene()
      local owner=get(get(get(param,'visitResponse'),'snapshot'),'owner')
      if get(param,'visitUid')~=prior.target or get(owner,'uid')~=prior.target then
        fail('上次访问未确认；不会重复提交')
      end
    end
  end
  if mode=='claim' then
    local p=floatState('BuildingFloatMeetingState')
    local model=get(p,'m_viewModel')
    if not p or not model or get(scene(),'isVisit')==true then fail('请先打开自己基建的会客室信用结算界面') end
    if get(model,'hasCreditSettled')==true or reward(root)==false then return nil,{status='completed',mode=mode,gained=0,reason='没有可领取信用'} end
    if reward(root)~=true or get(model,'hasCreditSettled')~=false or not count(get(model,'totalCredit'),2147483647)
      or get(model,'totalCredit')<=0 then fail('原生信用结算数据未就绪或可领信用为零') end
    j.owner=p; j.total=1; j.before=points
  else
    local p,rows,map=friends()
    local id=opts.friendId
    if not id then
      for _,row in ipairs(rows) do if not row.visited then id=row.friendId; break end end
    end
    if not id or not map[id] or map[id].visited then fail('目标不是已加载且今天未访问的好友') end
    j.owner=p;j.target=id;j.total=opts.maxVisits
  end
  return j
end
local function step(j)
  if B.clock()>=j.deadline then fail('等待原生信用或访问结果超时；未重发') end
  local account,points,root=S.session()
  if account~=j.account then fail('游戏账号已切换') end
  if j.mode=='claim' then
    if j.awaiting then
      if reward(root)==false and points>=j.before then
        j.gained=points-j.before; j.rows[1]={outcome='claimed',credit=j.gained}
        complete(j,'昨日信用已结算')
      end
      return
    end
    if not ready() then return end
    local p=floatState('BuildingFloatMeetingState')
    local model=get(p,'m_viewModel')
    if p~=j.owner or get(scene(),'isVisit')==true or reward(root)~=true
      or get(model,'hasCreditSettled')~=false or not count(get(model,'totalCredit'),2147483647)
      or get(model,'totalCredit')<=0 or points~=j.before then fail('会客室或可领信用已变化') end
    j.awaiting=true; j.deadline=B.clock()+30
    p:EventOnSettleCreditClicked()
    return
  end
  if not j.started then
    if not ready() then return end
    local p,_,map=friends()
    if p~=j.owner or not map[j.target] or map[j.target].visited then fail('好友名单或页面已变化') end
    j.started=true;j.awaiting=true;j.before=points;j.deadline=B.clock()+45
    p:VisitBuilding(j.target)
    j.owner=nil
    return
  end
  if not ready() then return end
  local p=floatState('BuildingFloatVisitState')
  if not p then return end
  local param=scene()
  local target=uid(get(param,'visitUid'))
  local confirmed=uid(get(get(get(get(param,'visitResponse'),'snapshot'),'owner'),'uid'))
  if get(param,'isVisit')~=true or not target or not confirmed then return end
  if j.awaiting then
    if target~=j.target then
      if target==j.last then return end
      fail('实际访问对象与预期好友不符；停止')
    end
    if confirmed~=target or points<j.before then fail('无法核实访问对象或信用变化') end
    local credit=points-j.before
    j.gained=j.gained+credit; j.seen[target]=true; j.last=target; j.awaiting=false
    j.rows[#j.rows+1]={friendId=target,credit=credit,outcome='visited'}
    if #j.rows>=j.total then complete(j,'已达到本次访问上限'); return end
    j.deadline=B.clock()+12
    return
  end
  if target~=j.last or confirmed~=target then fail('检测到外部访问切换；停止') end
  local nextFriend=get(p,'m_nextFriend')
  local nextId=uid(get(nextFriend,'uid'))
  if get(get(p,'_btnVisitNext'),'activeInHierarchy')~=true or not nextId then complete(j,'没有可继续访问的好友'); return end
  if j.seen[nextId] or get(nextFriend,'isVisited')~=false then complete(j,'下一位好友已经访问；停止'); return end
  j.awaiting=true;j.before=points;j.target=nextId;j.deadline=B.clock()+45
  p:EventOnVisitNextClicked()
end
function M.tick(j)
  if not pending(j) then return end
  local ok,err=pcall(step,j)
  if not ok then j.status='error'; j.message=tostring(err) end
end
DTNEXT_MAA_CREDIT=M
return M
