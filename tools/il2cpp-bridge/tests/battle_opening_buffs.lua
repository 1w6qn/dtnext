-- From repository root: lua tools/il2cpp-bridge/tests/battle_opening_buffs.lua
local root='tools/il2cpp-bridge/lua/'
for _,f in ipairs({'builtin/battle/main.lua','runtime/plugins/manager.lua','ui/overlay.lua',
    'builtin/battle/lua/battle_buffs.lua','builtin/battle/lua/ui_battle_buffs.lua'}) do
  assert(loadfile(root..f))
end
local B=dofile(root..'runtime/battle/core.lua')
local now,c,hud,destroyed=10,nil,nil,0
B.clock=function() return now end
B.context=function() return c end
B.time=function(v) return v.t,v.tick end
B.show=function(_,text) hud=text end
B.destroy=function() destroyed=destroyed+1;hud=nil end
B.privateAccess=function() end
CS={Torappu={Battle={Buff={INFINITY_TIME=999999}}},UnityEngine={
  VerticalWrapMode={Truncate=1},HorizontalWrapMode={Overflow=1},GUIUtility={}}}
local function list(...)
  local input,out=table.pack(...),{}
  out.Count=input.n
  for i=1,input.n do out[i-1]=input[i] end
  return out
end
local function collection(...)
  local items=table.pack(...)
  return {GetEnumerator=function()
    return {i=0,MoveNext=function(e) e.i=e.i+1;e.Current=items[e.i];return e.i<=items.n end}
  end}
end
local timed={key='timed',m_remainingTime=12}
local card={data={nameCn='阿米娅'},m_cardBuffs=list(timed),m_timeLimitedCardBuffs=list(timed),
  m_deckBuffContainer={m_deckBuffs=list({data={buff={buffKey='deck_key'}},stackCnt=3})}}
local function unit(owner,key)
  return {data={nameCn=owner==1 and '阿米娅' or '队友'},playerSide=owner,isAlive=true,
    buffContainer={m_buffUidMap=collection(
      {Value={isFinishedOrDisabled=false,key=key,validStackCnt=2,remainingTime=6,source={data={nameCn='华法琳'}}}},
      {Value={isFinishedOrDisabled=false,key='permanent',remainingTime=999999}},
      {Value={isFinishedOrDisabled=true,key='inactive'}},
      {Value={isFinishedOrDisabled=false,needRemove=true,key='about_to_remove'}})}}
end
local function controller(t)
  return {t=t,tick=t*30,isPlaying=true,playerSide=1,levelId='test_stage',
    m_globalBuffs=list({key='global_key'}),
    m_runeManager={runes=collection({valid=true,rData={key='rune_key'}},{valid=false,rData={key='invalid'}})},
    unitManager={characters=list(unit(1,'unit_key'),unit(2,'other_side'))},
    GetDeck=function(_,side) assert(side==1);return {cards=list(card)} end}
end
local p=dofile(root..'builtin/battle/lua/battle_buffs.lua')
p:enable();p:update();assert(p.data==nil)
c=controller(0.1);c.isPlaying=false;p:update();assert(p.data==nil)
c.isPlaying=true;p:update()
local s=p.data
assert(not s.late and #s.rows==6 and #s.issues==0)
assert(s.counts.global==2 and s.counts.card==2 and s.counts.unit==2)
assert(s.rows[1].key=='global_key' and s.rows[2].key=='rune_key' and s.rows[3].stacks==3)
assert(s.rows[4].remaining==12 and s.rows[5].remaining==nil and s.rows[6].remaining==6 and s.rows[6].source=='华法琳')
assert(hud:find('global_key',1,true))
c.m_globalBuffs=list({key='not_opening'});c.t=4;c.tick=120;p:update();assert(p.data==s)
c.tick=0;p:update();assert(p.data==s)
now=18;p:update();assert(hud==nil and p.data==s and destroyed>0)
c.isFinished=true;p:update();c.isFinished=false;p:update()
assert(p.data~=s and p.data.late and p.data.rows[1].key=='not_opening')

dofile(root..'ui/pages.lua');dofile(root..'builtin/battle/lua/ui_battle_buffs.lua')
local state,setting={},{enabled=true}
local ui={label=function() return {gameObject={}} end,box=function() return {gameObject={}} end,
  button=function(_,_,_,_,_,label,action) return {go={},click=action,label=label} end,
  active=function(o,v) o.visible=v end,text=function(o,t) o.text=t end}
local pages=DTNEXT_UI_PAGES.new(state,function(v) return v~=nil end)
local mgr={Get=function(_,id) assert(id=='battle-buffs');return setting end,
  SetOption=function(_,id,k,v) assert(id=='battle' and k=='buffsEnabled');setting.enabled=v;return true end}
DTNEXT_UI_BATTLE_BUFFS(state,ui,{manager=function() return mgr end,compact=function(v) return v end},pages)
pages:build(0,600,nil,{MiddleLeft=1});assert(pages:built())
pages:paint('combat-buffs');assert(state.buffDetails.text:find('deck_key',1,true))
state.buffButtons[2].click();pages:paint('combat-buffs')
assert(state.buffDetails.text:find('rune_key',1,true) and not state.buffDetails.text:find('deck_key',1,true))
state.buffButtons[5].click();assert(CS.UnityEngine.GUIUtility.systemCopyBuffer:find('unit_key',1,true))
state.buffButtons[1].click();assert(setting.enabled==false)
pages:paint('other');assert(not state.buffTargets.gameObject.visible)

c=controller(0);c.m_globalBuffs=nil;c.unitManager=nil
p:update();assert(#p.data.issues==2 and p.data.counts.global==1 and p.data.counts.card==2)
c=controller(0);c.m_globalBuffs={Count=600}
for i=0,599 do c.m_globalBuffs[i]={key=tostring(i)} end
p:update();assert(p.data.counts.global==513 and p.data.issues[1]=='limit')
state.buffFilter=2
state.buffButtons[4].click();pages:paint('combat-buffs');assert(state.buffOffset==8)
state.buffButtons[3].click();assert(state.buffOffset==0)
p:disable();assert(hud==nil and p.data==nil)
print('opening buff snapshot and panel regression passed')
