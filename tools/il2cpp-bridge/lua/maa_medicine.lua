-- Explicitly budgeted in-game AP supplies. Never use the premium-currency path.
local B=DTNEXT_BATTLE
local M={}
local get=B.get
local outstanding
local function fail(s) error(s,0) end
local function int(v,lo,hi)
  local n=tonumber(v)
  return n and n>=lo and n<=hi and n==math.floor(n) and n or nil
end
local function lookup(map,key)
  local fn=get(map,'TryGetValue')
  if type(fn)~='function' then fail('无法核实原生药剂库存') end
  local found,value=fn(map,key)
  if type(found)~='boolean' or (found and not value) then fail('原生药剂库存响应不完整') end
  if found then return value end
end
local function stock(root,id,inst)
  local all=get(root,'consumable')
  local byItem=lookup(all,id)
  local value=byItem and lookup(byItem,inst)
  if not value then return 0 end
  local n=int(get(value,'count'),0,2147483647)
  local expiry=int(get(value,'ts'),-1,9007199254740991)
  if n==nil or expiry==nil then fail('药剂实例数量或有效期不可核实') end
  return n,expiry
end
function M.checkOutstanding(account)
  if outstanding then
    if outstanding.account~=account or not M.receipt(outstanding) then fail('上次自动用药未得到库存和理智双重确认；不会重发') end
  end
end
function M.receipt(r)
  local account,_,root=DTNEXT_MAA_MALL.session()
  if account~=r.account then fail('用药期间游戏账号已切换') end
  local ap=int(get(get(root,'status'),'ap'),0,2147483647)
  local remaining=stock(root,r.id,r.inst)
  if ap and ap>=r.ap+r.gain and remaining==r.before-1 then
    if outstanding==r then outstanding=nil end
    return true
  end
  return false
end
function M.submit(view,page,cost,policy,expectedAccount)
  local S=DTNEXT_MAA_MALL
  local T=CS.Torappu
  local account,_,root=S.session()
  if account~=expectedAccount then fail('用药前游戏账号已切换') end
  M.checkOutstanding(account)
  if not B.alive(view) or get(view,'m_isOpen')~=true or get(view,'m_isApItemFlag')~=true
    or get(get(view,'m_pageListener'),'page')~=page or tonumber(get(view,'m_cacheNeedCount'))~=cost
    or get(T.UI.UIPageController,'activePage')~=page then fail('当前不是本次任务打开的药剂界面') end
  local ap=int(get(get(root,'status'),'ap'),0,2147483647)
  if not ap then fail('无法核实用药前的理智') end
  if ap>=cost then return nil end
  local tab=get(view,'_useApItemView')
  if not B.alive(tab) or get(get(tab,'gameObject'),'activeInHierarchy')~=true then fail('药剂列表尚未就绪') end
  B.privateAccess(T.UI.Home.HomeAPUseApItemView)
  local list=get(get(tab,'m_itemAdapter'),'itemInfo')
  local n=int(get(list,'Count'),0,128)
  local now=int(get(T.DateTimeUtil,'timeStampNow'),1,9007199254740991)
  local apSupply=B.enum(T.ItemType.AP_SUPPLY)
  if n==nil or not now or apSupply==nil then fail('无法核实原生药剂列表') end
  local picked
  for i=0,n-1 do
    local row=get(list,i)
    local id=get(row,'itemId')
    if policy.allowed[id] and B.enum(get(row,'type'))==apSupply then
      local inst=int(get(row,'instId'),0,2147483647)
      if inst then
        local count,expires=stock(root,id,inst)
        local gain=int(row:GetAp(),1,2147483647)
        if count>0 and (expires<=0 or expires>now) and gain and ap+gain>=cost then
          local order=expires>0 and expires or math.huge
          if not picked or order<picked.order or (order==picked.order and gain<picked.gain) then
            picked={account=account,id=id,inst=inst,ap=ap,gain=gain,before=count,order=order,type=get(row,'type')}
          end
        end
      end
    end
  end
  if not picked then fail('没有一份在白名单内、未过期且能满足下一场的药剂；未用药') end
  local class=T.UI.UIItemViewModel
  local one=class()
  one:LoadGameData(picked.id,picked.type)
  one.instId=picked.inst; one.itemCount=1
  if one.itemId~=picked.id or B.enum(one.type)~=apSupply or one.instId~=picked.inst
    or one:GetItemCount()~=1 or one:GetAp()~=picked.gain then fail('原生单剂模型校验失败；未用药') end
  local payload=CS.System.Collections.Generic.List(class)()
  payload:Add(one)
  if tonumber(payload.Count)~=1 or stock(root,picked.id,picked.inst)~=picked.before then
    fail('药剂库存或提交数量已变化；未用药')
  end
  outstanding=picked -- reserve before the native call, even if it throws after dispatch.
  view:SendUseApItemService(payload)
  return picked
end
DTNEXT_MAA_MEDICINE=M
return M
