-- Run from the repository root with Lua 5.3+.
local root='tools/il2cpp/bridge/lua/'
local now,localSession=20,true
local function get(t,k,d)
  if t and t[k]~=nil then return t[k] end
  return d
end
local function list(...)
  local t={Count=select('#',...)}
  for i=1,t.Count do t[i-1]=select(i,...) end
  return t
end
local emptyRunes={}
function emptyRunes:GetEnumerator() return {MoveNext=function() return false end} end
local c={isAutoChessMode=true,isFinished=false,isPlaying=true,playerSide=1,levelId='fixture',
  m_globalBuffs=list({key='round1'}),m_runeManager={runes=emptyRunes},unitManager={characters=list()}}
function c:GetDeck() return {cards=list()} end
local center={currentRound=1,selfPlayerIndex=1,playerViewIndex=1,inObMode=false,
  isMultiPlayerHelp=false,battleStatus={battleFinished=false}}
local phase={inSelfBattleState=true}
DTNEXT_BATTLE={get=get,number=tonumber,clock=function() return now end,
  time=function() return now,now*30 end,context=function() return c end,array=function() return {} end,
  privateAccess=function() end}
local plugin
DTNEXT_CONTEXT={localSession=function() return localSession end,plugin=function() return plugin end}
CS={Torappu={Battle={Buff={INFINITY_TIME=99999}}}}
dofile(root..'builtin/stronghold-helper/lua/stronghold_source.lua')
DTNEXT_STRONGHOLD_SOURCE.context=function() return {controller=c,center=center,phase=phase} end
plugin=dofile(root..'builtin/battle/lua/battle_buffs.lua')
local H=dofile(root..'ui/inline_hud.lua')
local mounts={}
local inline=setmetatable({wanted={},M={}},H)
function inline:dock(_,id,anchor,rows,buttons)
  assert(id=='combat-buffs')
  if anchor then mounts[#mounts+1]={rows=rows,buttons=buttons};return true end
end
local context={kind='stronghold',c=c,round={}}
inline:buffs(context,nil)
assert(#mounts==1 and mounts[1].buttons[1][1]=='本场增益','same-round HUD entry must work with only its native round anchor')
inline.wanted.quickBuffs=true
inline:buffs(context,nil)
assert(mounts[#mounts].buttons[1][1]=='启用')
plugin:enable();plugin:update()
assert(plugin.data.live and plugin.data.round==1 and plugin.data.rows[1].key=='round1')
assert(plugin.untilTime==nil,'Stronghold does not use the seven-second ordinary HUD window')
c.m_globalBuffs=list({key='newEffect'})
now=now+8;plugin:update()
assert(plugin.data.rows[1].key=='newEffect','re-read actual effects well after opening')
inline:buffs(context,nil)
assert(mounts[#mounts].rows[2]=='newEffect')
c.isPlaying=false;now=now+1;c.m_globalBuffs=list({key='pausedNewEffect'});plugin:update()
assert(plugin.data.rows[1].key=='newEffect','paused battle retains last actual sample')
c.isPlaying=true
center.currentRound=2;c.m_globalBuffs=list({key='onlyRound2'})
local before=#mounts
inline:buffs(context,nil)
assert(#mounts==before+1 and mounts[#mounts].rows[2]==nil,'new round must not display old data before sampler refresh')
plugin:update()
assert(plugin.data.round==2 and plugin.data.rows[1].key=='onlyRound2')
for _,toggle in ipairs({
  function(v) center.inObMode=v end, function(v) center.isMultiPlayerHelp=v end,
  function(v) center.battleStatus.battleFinished=v end, function(v) phase.inSelfBattleState=not v end,
  function(v) center.playerViewIndex=v and 2 or 1 end,function(v) localSession=not v end,
}) do
  toggle(true);plugin:update()
  assert(plugin.data==nil and plugin.activeRound==nil)
  before=#mounts;inline:buffs(context,nil);assert(#mounts==before)
  toggle(false);plugin:update();assert(plugin.data and plugin.data.round==2)
end
c={isPlaying=true,isFinished=false,levelId='ordinary',playerSide=1,m_globalBuffs=list({key='initial'}),
  m_runeManager={runes=emptyRunes},unitManager={characters=list()},GetDeck=function() return {cards=list()} end}
plugin:update()
assert(plugin.data and not plugin.data.live and plugin.untilTime==now+7)
c.m_globalBuffs=list({key='later'})
now=now+9;plugin:update()
assert(plugin.data.rows[1].key=='initial','ordinary mode remains a single opening snapshot')
assert(loadfile(root..'builtin/battle/lua/ui_battle_buffs.lua'))
print('battle_buffs: native-round scope, live refresh, HUD fallback, and ordinary snapshot passed')
