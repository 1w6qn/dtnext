-- Native credit shop. No coordinates, synthetic requests or paid currencies.
local B=DTNEXT_BATTLE
local M={}
local get=B.get
local function fail(s) error(s,0) end
local function count(value,limit)
  local n=tonumber(value)
  if n and n>=0 and n<=limit and n==math.floor(n) then return n end
end
local function visible(o)
  return B.alive(o) and get(get(o,'gameObject'),'activeInHierarchy')==true
end
local function find(kind,check)
  local list=CS.UnityEngine.Object.FindObjectsOfType(typeof(kind))
  local n=count(get(list,'Length'),64)
  if not n then fail('无法核实游戏商店界面') end
  local result
  for i=0,n-1 do
    local o=get(list,i)
    if visible(o) and (not check or check(o)) then
      if result then fail('同时检测到多个商店窗口') end
      result=o
    end
  end
  return result
end
function M.session()
  local T=CS.Torappu
  local network=T.Network.Networker
  B.privateAccess(network)
  local account=get(get(network,'instance'),'uid')
  local root=get(get(T.PlayerData,'instance'),'data')
  local points=count(get(get(root,'status'),'socialPoint'),2147483647)
  if type(account)~='string' or account=='' or points==nil then fail('无法核实游戏账号或信用余额') end
  -- NotifyDataChanged can replace the entire PlayerDataModel on a successful purchase.
  return account,points,root
end
local function board()
  local U=CS.Torappu.UI
  local S=U.Shop
  B.privateAccess(U.State); B.privateAccess(S.ShopSocialState)
  local state=find(S.ShopSocialState,function(o) return get(o,'isResumed')==true end)
  if not state then return nil end
  local account,points=M.session()
  local bean=state:GetCacheBean()
  local list=get(bean,'shopCreditList')
  local n=count(get(list,'Count'),128)
  if not n then fail('无法核实信用商店商品列表') end
  local ctx={owner=state,account=account,points=points,cycle=count(get(bean,'refreshTime'),9007199254740991),
    rows=B.array(),index={},canClaimCredit=get(bean,'ableToGet')==true}
  for i=0,n-1 do
    local native=get(list,i)
    local goods=get(native,'socialViewModel')
    local item=get(goods,'item')
    local id=get(goods,'goodId')
    if type(id)~='string' or id=='' or ctx.index[id] then fail('信用商品 ID 不可核实') end
    local row={goodId=id,name=get(goods,'displayName'),itemId=get(item,'id'),itemCount=count(get(item,'count'),2147483647),
      price=count(get(goods,'price'),999999),remaining=count(get(goods,'availCount'),2147483647),discount=tonumber(get(goods,'discount'))}
    ctx.rows[#ctx.rows+1]=row
    ctx.index[id]={row=row,native=native}
  end
  return ctx
end
function M.list()
  local c=board()
  if not c then fail('请先打开游戏信用商店') end
  return {rows=c.rows,canClaimCredit=c.canClaimCredit,balance=c.points,refreshTime=c.cycle}
end
local function detail()
  local S=CS.Torappu.UI.Shop
  B.privateAccess(S.ShopDetailCommonView); B.privateAccess(S.ShopDetailComplexView)
  return find(S.ShopDetailCommonView,function(o) return get(o,'isActiveAndEnabled')==true end)
end
function M.blocked()
  local U=CS.Torappu.UI
  return find(U.CommonDialog,function(o) return get(o,'isShowing')~=false end)~=nil
    or find(U.UIGainItemFloatPanel)~=nil
end
local lastAttempt
local function submit(view,id,maxPrice,expected,beforeDispatch)
  if not view then fail('请先打开目标信用商品的详情') end
  local T=CS.Torappu
  local model=get(view,'m_cacheViewModel')
  local credit,shop=B.enum(T.ShopDetailPriceType.SOCIAL),B.enum(T.ShopType.SOCAILSHOP)
  if not model or not credit or not shop or get(model,'goodId')~=id
    or B.enum(get(model,'priceType'))~=credit or B.enum(get(model,'shopType'))~=shop then
    fail('当前详情不是指定信用商品；未购买')
  end
  local kind=view:GetType().Name
  if kind=='ShopDetailComplexView' then
    if tonumber(get(view,'m_shopBuyCount'))~=1 then fail('信用购买数量不是 1；未购买') end
  elseif kind~='ShopDetailCommonView' then fail('不支持这个信用商品详情类型') end
  local price=count(get(model,'price'),999999)
  local left=count(get(model,'ableToBuyCount'),2147483647)
  local account,points=M.session()
  if not price or price>maxPrice or not left or left<1 or points<price then
    fail('商品数量、价格上限或信用余额校验失败；未购买')
  end
  if expected then
    local row=expected.row
    local item=get(model,'soldItem')
    if account~=expected.account or points~=expected.points or price~=row.price or left~=row.remaining
      or get(item,'id')~=row.itemId or tonumber(get(item,'count'))~=row.itemCount then
      fail('信用商品、库存或余额在打开详情后变化；未购买')
    end
  end
  if lastAttempt and lastAttempt.account==account and lastAttempt.id==id
    and lastAttempt.points==points and lastAttempt.left==left then fail('此商品已提交过，等待原生状态变化') end
  if beforeDispatch then beforeDispatch() end
  lastAttempt={account=account,id=id,points=points,left=left}
  view:OnClick()
  return {accepted=true,goodId=id,price=price,quantity=1,note='已调用原生购买入口；提交不代表到账'}
end
function M.buy(p) return submit(detail(),p.goodId,p.maxUnitPrice) end
local function pending(j) return j and j.status=='running' end
M.pending=pending
local function phase(j,name,seconds)
  j.phase=name; j.deadline=B.clock()+seconds
end
function M.stop(j)
  if pending(j) then
    j.status='stopped'; j.message='已停止信用采购；已提交的商品不会撤回'
  end
end
function M.view(j)
  if not j then return {status='idle'} end
  return {status=j.status,phase=j.phase,message=j.message,total=j.total,processed=#j.results,
    rows=j.results,spent=j.spent,inFlight=j.inFlight and j.inFlight.row.goodId}
end
local function decide(c,rule,available)
  local entry=c.index[rule.goodId]
  local row=entry and entry.row
  if not row then return nil,'未找到商品' end
  if not row.remaining or row.remaining<1 then return nil,'无可购库存' end
  if not row.price or row.price>rule.maxUnitPrice then return nil,'价格超限或未知' end
  if not row.itemCount or row.itemCount<1 or type(row.itemId)~='string' or row.itemId=='' then
    return nil,'无法核实商品内容'
  end
  if row.price>available then return nil,'超出剩余预算或信用保留额' end
  return entry
end
function M.start(opts,prior)
  if detail() or M.blocked() then fail('请先关闭游戏弹窗，回到信用商店列表') end
  local c=board()
  if not c or not c.cycle or c.cycle==0 then fail('请先打开信用商店并等待本期货架加载完毕') end
  if not opts.dryRun and prior and prior.inFlight then
    local x=prior.inFlight
    local live=c.index[x.row.goodId]
    if c.account==prior.account and c.cycle==prior.cycle and
      (c.points~=x.points-x.row.price or not ((live and live.row.remaining==x.row.remaining-1)
        or (not live and x.row.remaining==1))) then
      fail('上次购买结果仍未确认；请在游戏中核对，当前会话不会重发')
    end
  end
  local j={status='running',owner=c.owner,account=c.account,cycle=c.cycle,rules=opts.priorities,
    results=B.array(),total=#opts.priorities,spent=0,budget=opts.maxSpend,reserve=opts.reserve}
  if opts.dryRun then
    local projected=0
    for _,rule in ipairs(j.rules) do
      local entry,reason=decide(c,rule,math.min(j.budget-projected,c.points-j.reserve-projected))
      local row=entry and entry.row
      if row then projected=projected+row.price end
      j.results[#j.results+1]={goodId=rule.goodId,outcome=row and 'planned' or 'skipped',price=row and row.price,reason=reason}
    end
    return nil,{status='preview',rows=j.results,total=j.total,processed=j.total,projectedSpend=projected,balance=c.points}
  end
  phase(j,'board',15)
  return j
end
local function check(c,j)
  if c.owner~=j.owner or c.account~=j.account or c.cycle~=j.cycle then fail('信用商店、账号或货架周期已变化；停止采购') end
end
local function finishRow(j,result)
  j.results[#j.results+1]=result
  j.selected=nil; j.inFlight=nil
  if #j.results>=j.total then
    j.phase=nil; j.status='completed'; j.message='信用采购队列已处理完毕'
  else phase(j,'board',15) end
end
local function step(j)
  if B.clock()>=j.deadline then fail('等待原生商店或购买回执超时；未重发操作') end
  if not visible(j.owner) or M.session()~=j.account then fail('已离开原生信用商店或切换账号') end
  if M.blocked() then return end
  local rule=j.rules[#j.results+1]
  local view=detail()
  if j.phase=='detail' then
    if not view then return end
    local x=j.selected
    submit(view,rule.goodId,rule.maxUnitPrice,x,function()
      -- A native exception can occur after dispatch. Never replay here.
      j.inFlight=x
      phase(j,'receipt',90)
    end)
    return
  end
  if view then
    if j.phase=='board' then fail('检测到非队列打开的游戏商品详情；停止采购') end
    return
  end
  local c=board()
  if not c then return end
  check(c,j)
  if j.phase=='receipt' then
    local x=j.inFlight
    local live=c.index[rule.goodId]
    if c.points==x.points-x.row.price and ((live and live.row.remaining==x.row.remaining-1)
      or (not live and x.row.remaining==1)) then
      j.spent=j.spent+x.row.price
      finishRow(j,{goodId=rule.goodId,outcome='purchased',price=x.row.price})
    end
    return
  end
  local entry,reason=decide(c,rule,math.min(j.budget-j.spent,c.points-j.reserve))
  if not entry then finishRow(j,{goodId=rule.goodId,outcome='skipped',reason=reason}); return end
  j.selected={row=entry.row,points=c.points,account=c.account}
  phase(j,'detail',15)
  CS.Torappu.UI.Shop.ShopDetailDataCache.ApplyDetailItem(entry.native)
end
function M.tick(j)
  if not pending(j) then return end
  local ok,err=pcall(step,j)
  if not ok then j.status='error'; j.message=tostring(err) end
end
DTNEXT_MAA_MALL=M
return M
