-- Opt-in, native local single-player training stream. Never starts a game.
local B,S=DTNEXT_BATTLE,DTNEXT_STRONGHOLD_SOURCE
local C={interval=.25,enabled=false,nextPoll=0,hooks={}}
local SCHEMA='dtnext-stronghold-training/v1'
local phases={[1]='loading',[2]='special_prepare',[3]='prepare',[4]='battle',[5]='help_battle',
  [6]='boss_battle',[7]='settle',[8]='end',[9]='pause',[100]='battle_waiting',
  [101]='boss_prepare_waiting',[102]='prepare',[103]='special_prepare',[104]='boss_battle'}
local endings={[1]='norm_boss_win',[2]='hide_boss_fail',[3]='hide_boss_win',[4]='game_over'}
local function get(o,k) return B.get(o,k) end
local function num(o,k)
  local x=B.number(get(o,k))
  if x and x==x and math.abs(x)<math.huge then return x end
end
local function code(o,k)
  local x=get(o,k)
  if type(x)=='string' and #x<=96 and x:match('^[%w_.-]+$') then return x end
end
local function flag(o,k)
  local x=get(o,k)
  if type(x)=='boolean' then return x end
end
local function id(o,k) return num(o,k) or B.enum(get(o,k)) end
local function list(rows,cap,convert,quality,key)
  local count=num(rows,'Count') or num(rows,'Length')
  if not count or count%1~=0 or count<0 then quality[#quality+1]=key..'_unreadable'; return nil end
  if count>cap then quality[#quality+1]=key..'_truncated' end
  local result=B.array()
  for i=0,math.min(count,cap)-1 do
    local row=get(rows,i)
    if row then result[#result+1]=convert(row) else quality[#quality+1]=key..'_entry_missing' end
  end
  return result
end
local function knownSoloMode(mode)
  if mode=='mode_single_funny' then return true end
  local index=type(mode)=='string' and mode:match('^mode_single_(%d+)$')
  local n=index and tonumber(index)
  return n and n>=1 and n<=20 and tostring(n)==index
end
local function scope(center)
  local service=(DTNEXT_PLUGINS or {})['local-service']
  return center and service and service.localLicense==true and service.phase=='synced'
    and type(service.endpoint)=='string' and service.endpoint:match('^http://127%.0%.0%.1:%d+$')
    and S.localSession() and code(center,'actId')=='act3autochess'
    -- The native client no longer has isMultiPlayerBattle. A known solo mode
    -- positively identifies the scope, including preparation and settlement.
    and knownSoloMode(get(center,'modeId'))
    and flag(center,'isMultiPlayerHelp')==false and flag(center,'inObMode')==false
    and num(center,'selfPlayerIndex')~=nil and num(center,'selfPlayerIndex')>=0
    and num(center,'selfPlayerIndex')%1==0 and num(center,'selfPlayerIndex')==num(center,'playerViewIndex')
end
local function phase(ctx) return phases[id(ctx.phase,'currentState')] end
local function collect(ctx,round,stage)
  local center=ctx.center
  local player=get(center,'selfPlayerData')
  local shop=get(center,'shopDataModel')
  local board=get(center,'selfPlayerBattleData')
  local battle=get(center,'battleStatus')
  local q=B.array()
  local r={round=round,phase=stage,quality=q}
  r.battleTime,r.battleTick=B.time(ctx.controller)
  if player then
    r.economy={hp=num(player,'hp'),coins=num(player,'shopCoin'),shopLevel=num(player,'shopLevel'),
      deploymentLimit=num(player,'maxDeploymentCnt'),handCount=num(center,'chessCountInHand')}
  else q[#q+1]='player_data_unavailable' end
  if shop then
    r.shop={level=num(shop,'level'),coins=num(shop,'currentCoin'),refreshPrice=num(shop,'refreshPrice'),
      refreshSeq=num(shop,'refreshSeq'),upgradePrice=num(shop,'upgradePrice'),freeRefreshCount=num(shop,'freeRefreshCnt'),
      goods=list(get(shop,'chessGoods'),32,function(x)
        return {chessId=code(x,'chessId'),slot=num(x,'slotId'),price=num(x,'price'),frozen=flag(x,'isFrozen')}
      end,q,'shop_goods')}
  else q[#q+1]='shop_model_unavailable' end
  if board then
    local function item(x) return {id=num(x,'instId'),chessId=code(x,'chessId')} end
    r.board={chars=list(get(board,'charChesses'),96,function(x)
        local char=item(x)
        char.equipSlots=list(get(x,'equipSlots'),16,function(slot) return B.number(slot) or false end,q,'equip_slots')
        return char
      end,q,'chars'),
      equipment=list(get(board,'equipChesses'),96,item,q,'equipment'),
      magic=list(get(board,'magicChesses'),96,item,q,'magic'),
      positions=list(get(board,'chessPositionInfos'),128,function(x)
        return {id=num(x,'instId'),position=num(x,'position'),kind=id(x,'chessType'),direction=id(x,'direction')}
      end,q,'positions'),
      bonds=list(get(board,'playerBondStatus'),96,function(x)
        return {bondId=code(x,'bondId'),stacks=num(x,'stackCnt'),chars=num(x,'charCnt'),active=flag(x,'isActive')}
      end,q,'bonds')}
  else q[#q+1]='board_model_unavailable' end
  if battle then
    r.battle={boss=flag(center,'inBossRound'),finished=flag(battle,'battleFinished'),
      total=num(battle,'enemyCntInTotal'),remaining=num(battle,'curEnemyCnt'),
      escaped=num(battle,'enemyEscapedDisplay'),hpLost=num(battle,'lostHpDisplay'),bossHpRatio=num(battle,'bossHpRatio')}
  else q[#q+1]='battle_model_unavailable' end
  return r
end
local function record(op,...) return dtnext.record('stronghold-'..op,...) end
local function drops()
  local m=dtnext.metrics()
  return m and m.dropped or 0
end
local function emit(j,kind,fields)
  if j.exportFailed or j.outputClosed then return false end
  if j.sequence>=19999 and kind~='end' then j.limited=true; return false end
  j.sequence=j.sequence+1
  fields.schema=SCHEMA; fields.type=kind; fields.seq=j.sequence
  fields.elapsed=math.max(0,B.clock()-j.started)
  local ok,err=record('line',j.output.id,B.json(fields))
  if not ok then j.exportFailed=true; C.error=tostring(err or 'recording error'); return false end
  return true
end
local function close(reason)
  local j=C.session
  if not j then return end
  if not j.outputClosed then
    emit(j,'end',{reason=reason,firstRound=j.firstRound,lastRound=j.round,ending=j.ending,
      partial=j.partial or not j.ending or not j.resultObserved or j.limited
        or #j.missingHooks>0 or drops()>j.droppedBegin or j.gaps>0,
      snapshots=j.samples,actionRequests=j.actions,roundResults=j.results,missingHooks=j.missingHooks,
      gaps=j.gaps,nativeCallbackDrops=math.max(0,drops()-j.droppedBegin)})
    local ok,err=record('close',j.output.id)
    if not ok then C.error=tostring(err or 'recording close error') end
    j.outputClosed=true
  end
  C.lastPath=j.output.path
  C.session=nil
end
local defs={{'ReqBuyChess',3,'buy',{'slot','special'}},{'ReqShopFrozen',1,'freeze',{'frozen'}},
  {'ReqShopUpgrade',0,'upgrade'},{'ReqShopRefresh',0,'refresh'},{'ReqMoveChess',0,'move'},
  {'ReqUseMagic',1,'magic',{'id'}},{'ReqEquipItem',3,'equip',{'item','target','replace'}},
  {'ReqPrepareReady',1,'ready',{'ready'}},{'ReqSpPrepareSelect',1,'special_choice',{'slot'}},
  {'ReqSelfChoiceSelect',1,'self_choice',{'slot'}},{'ReqSellOrDestroy',1,'sell_or_destroy'},
  {'ReqGiveUp',0,'give_up'}}
local function action(def,a,b,c,capturedMs)
  local j=C.session
  if not (j and scope(j.center)) then return end
  local round=num(j.center,'currentRound')
  if not round or round<1 then return end
  local ms=B.number(capturedMs)
  local fields={round=round,action=def[3],accepted='unknown',
    captureOffsetMs=ms and math.max(0,ms-j.output.id)}
  local keys=def[4]
  if keys then
    local values={a,b,c}
    for i,key in ipairs(keys) do
      local v=values[i]
      if key=='ready' or key=='special' or key=='frozen' then
        if type(v)=='boolean' then fields[key]=v
        elseif v==0 or v==1 then fields[key]=v==1 end
      else
        local value=B.number(v)
        if value and value%1==0 and value>=-2147483648 and value<=4294967295 then
          fields[key]=value>=2147483648 and value-4294967296 or value
        end
      end
    end
  end
  if emit(j,'action_request',fields) then j.actions=j.actions+1 end
end
local function install()
  local missing=B.array()
  for _,def in ipairs(defs) do
    local ok,hook=pcall(B.hook,'Torappu.Battle.AutoChess','AutoChessDataBridgeLocalPlayer',def[1],def[2],
      function(_,a,b,c,ms) action(def,a,b,c,ms) end)
    if ok then C.hooks[#C.hooks+1]=hook else missing[#missing+1]=def[3] end
  end
  return missing
end
local function uninstall()
  for _,hook in ipairs(C.hooks) do pcall(dtnext.trace_unhook,hook) end
  C.hooks={}
end
local function reset(reason)
  close(reason)
  uninstall()
  C.completedCenter,C.origin=nil,nil
end
function C.configure(enabled)
  if enabled==C.enabled then return end
  C.enabled=enabled
  if not enabled then reset('disabled') else C.error=nil; C.nextPoll=0 end
end
function C.stop() reset('disabled'); C.enabled=false end
function C.update()
  if not C.enabled then return end
  local now=B.clock()
  if now<C.nextPoll then return end
  C.nextPoll=now+C.interval
  local ok,ctx=pcall(S.context)
  if not ok then
    if C.session then C.session.gaps=C.session.gaps+1 end
    return
  end
  if not ctx or not scope(ctx.center) then
    if C.session or C.completedCenter or C.origin then reset('left_local_solo_scene') end
    return
  end
  local center=ctx.center
  local round,stage=num(center,'currentRound'),phase(ctx)
  local activity,mode=code(center,'actId'),code(center,'modeId')
  if stage=='loading' then
    if C.session or C.completedCenter then reset('new_loading') end
    if activity and mode then C.origin={center=center,activity=activity,mode=mode} end
    return
  end
  if not (round and round%1==0 and round>=1 and stage and activity and mode) then return end
  if C.completedCenter==center then
    if round>=C.completedRound then return end
    C.completedCenter=nil
  end
  if C.session and (C.session.center~=center or round<C.session.round or activity~=C.session.activity or mode~=C.session.mode) then reset('new_run') end
  if not C.session then
    if stage=='settle' or stage=='end' then return end
    local output,err=record('open')
    if not output then C.error=tostring(err or 'recording open error'); C.nextPoll=now+5; return end
    C.error=nil
    local origin=C.origin
    local proven=origin and origin.center==center and origin.activity==activity and origin.mode==mode
      and round==1 and (stage=='prepare' or stage=='special_prepare')
    C.origin=nil
    local j={output=output,center=center,started=now,sequence=0,firstRound=round,round=round,
      activity=activity,mode=mode,samples=0,actions=0,results=0,gaps=0,droppedBegin=drops(),
      partial=not proven,missingHooks=install()}
    C.session=j
    emit(j,'run',{activityId=activity,modeId=mode,firstRound=round,firstPhase=stage,partial=j.partial,
      clientVersion=code(CS.UnityEngine.Application,'version'),scope='local_solo',missingHooks=j.missingHooks})
  end
  local j=C.session
  if round>j.round and not j.resultObserved then j.gaps=j.gaps+1 end
  if round>j.round then j.resultObserved,j.sawBattleOpen=false,false end
  local battleFinished=flag(get(center,'battleStatus'),'battleFinished')
  local inBattle=stage=='battle' or stage=='boss_battle'
  if inBattle and battleFinished==false then j.sawBattleOpen=true end
  local transition=round~=j.round or stage~=j.stage
  local resultDue=not j.resultObserved and j.sawBattleOpen and battleFinished==true
    and (inBattle or stage=='settle')
  local due=transition or resultDue or not j.nextState or now>=j.nextState
  local read,state
  if due then read,state=pcall(collect,ctx,round,stage); j.nextState=now+1 end
  if read then
    if #state.quality>0 then j.gaps=j.gaps+1 end
    if emit(j,'state',state) then j.samples=j.samples+1 end
    if resultDue and state.battle and state.battle.finished==true then
      j.resultObserved=true
      if emit(j,'round_result',{round=round,phase=stage,observed=state.battle,economy=state.economy}) then j.results=j.results+1 end
    end
  elseif due then
    j.gaps=j.gaps+1
    emit(j,'gap',{round=round,phase=stage,reason='snapshot_unavailable'})
  end
  j.round,j.stage=round,stage
  if stage=='settle' or stage=='end' then
    j.ending=endings[id(get(center,'settleDataModel'),'endingStatus')]
    if j.ending or stage=='end' then
      reset('settled')
      C.completedCenter,C.completedRound=center,round
    end
  end
  if j.limited or j.exportFailed then
    reset(j.limited and 'record_limit' or 'writer_failed')
    C.completedCenter,C.completedRound=center,round
  end
end
function C.status()
  local j=C.session
  local status=(j or C.lastPath) and record('status') or nil
  return {enabled=C.enabled,active=j~=nil,path=j and j.output.path or C.lastPath,
    snapshots=j and j.samples,actionRequests=j and j.actions,roundResults=j and j.results,
    written=status and status.written,dropped=status and status.dropped,error=C.error or (status and status.error)}
end
DTNEXT_STRONGHOLD_TRAINING=C
return C
