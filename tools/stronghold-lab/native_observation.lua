-- One read-only observation, in an explicitly selected loopback practice session.
local requestId=__REQUEST_ID__
local endpoint=__ENDPOINT__
local B,S=DTNEXT_BATTLE,DTNEXT_STRONGHOLD_SOURCE
if not B or not S then
  dtnext.emit('stronghold-lab','native-observation',
    '{"requestId":"'..requestId..'","value":{"status":"local-observation-runtime-unavailable"}}')
  return
end
local function checked(v, lo, hi)
  local n=B.number(v)
  assert(n and n>=lo and n<=hi and n%1==0, 'native field is missing or out of range')
  return n
end
local function observe()
  local g=B.get
  local service=(DTNEXT_PLUGINS or {})['local-service']
  if not service or not S.localSession() or service.endpoint~=endpoint then
    return {status='not-local-session'}
  end
  local training=(DTNEXT_PLUGINS or {})['battle-training']
  if training and g(training,'enabled')~=false then return {status='training-modifiers-enabled'} end
  local context=S.context()
  if not context then return {status='no-regulation-scene'} end
  local center=context.center
  if g(center,'actId')~='act3autochess' or g(center,'modeId')~='mode_single_funny' then
    return {status='unsupported-scenario'}
  end
  local own=checked(g(center,'selfPlayerIndex'),0,3)
  if g(center,'inObMode')~=false or g(center,'isMultiPlayerHelp')~=false
      or g(center,'inBossRound')~=false or g(center,'playerViewIndex')~=own then
    return {status='unsupported-view'}
  end
  if g(context.phase,'inMainPrepareState')~=true then return {status='not-preparation'} end
  local player=assert(g(center,'selfPlayerData'))
  local shop=assert(g(center,'shopDataModel'))
  if B.enum(g(shop,'goodsType'))~=0 or g(shop,'specialRefresh')~=false then
    return {status='not-ordinary-shop'}
  end
  local rows=assert(g(shop,'chessGoods'))
  local goods=B.array()
  for i=0,checked(g(rows,'Count'),0,16)-1 do
    local good=assert(rows[i])
    local chess=g(good,'chessId')
    if chess~=nil and chess~='' then
      assert(type(chess)=='string' and #chess<=80 and chess:match('^chess_[%w_]+$'), 'unknown shop entry')
      local frozen=g(good,'isFrozen')
      assert(type(frozen)=='boolean', 'missing frozen state')
      goods[#goods+1]={slot=checked(g(good,'slotId'),0,31),chess=chess,
        price=checked(g(good,'price'),0,255),frozen=frozen}
    end
  end
  local stage=g(center,'stageId')
  assert(type(stage)=='string' and stage:match('^act3autochess_m%d%d$'), 'unknown stage')
  local coin=checked(g(shop,'currentCoin'),0,255)
  if coin~=checked(g(player,'shopCoin'),0,255) then return {status='shop-syncing'} end
  return {status='ready',activity='act3autochess',mode='mode_single_funny',stage=stage,
    seed=checked(g(center,'stageRandomSeed'),-2147483648,2147483647),
    round=checked(g(center,'currentRound'),1,15),coin=coin,
    hp=checked(g(g(player,'playerStatus'),'hp'),1,255),level=checked(g(shop,'level'),1,6),
    refresh=checked(g(shop,'refreshSeq'),0,2147483647),freeRefresh=checked(g(shop,'freeRefreshCnt'),0,127),
    refreshPrice=checked(g(shop,'refreshPrice'),0,255),upgradePrice=checked(g(shop,'upgradePrice'),0,255),
    goods=goods}
end
local ok,value=pcall(observe)
local packet=B.json({requestId=requestId,value=ok and value or {status='field-error'}})
assert(#packet<=3500,'native sample exceeds event limit')
dtnext.emit('stronghold-lab','native-observation',packet)
