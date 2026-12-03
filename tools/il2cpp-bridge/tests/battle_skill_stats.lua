-- From repository root: lua tools/il2cpp-bridge/tests/battle_skill_stats.lua
local root='tools/il2cpp-bridge/lua/'
assert(loadfile(root..'runtime/automation/main.lua'))
local B=dofile(root..'runtime/battle/core.lua')
local c={levelId='fixture',isPlaying=true}
local samples=0
B.context=function() return c end
B.time=function() return 0 end
B.clock=function() return 0 end
local hooks,denied={},{}
B.hook=function(_,class,method,_,cb)
  local key=class..'.'..method
  if denied[key] then error('native hook unavailable') end
  hooks[key]=cb
  return key
end
dtnext={metrics=function() return {dropped=samples} end,trace_unhook=function(k) hooks[k]=nil end}
CS={UnityEngine={Application={platform=1},RuntimePlatform={Android=2},VerticalWrapMode={Truncate=1},GUIUtility={}},
  Torappu={Battle={Modifier={TargetType={HP=1}},SideType={ALLY=1,ENEMY=2}}}}
dofile(root..'builtin/battle/lua/combat_feed.lua')
local p=dofile(root..'builtin/battle/lua/battle_stats.lua')
local actor={instanceUid=11,playerSide=1,side=1,data={charId='amiya',nameCn='阿米娅',isToken=false},
  skill={data={name='测试技能',skillId='sk1'}}}
local twin={instanceUid=12,playerSide=1,side=1,data=actor.data,skill=actor.skill}
local enemy={instanceUid=4,side=2}
local logger={m_controller=c}
local function hook(h,a,b,t) hooks[h](a,b,nil,nil,0,t) end
local function mod(who,target,value,at,heal)
  hook('BattleLogger.LogModifier',logger,{source=who,target=target,targetType=1,isCancelled=false,
    isDamage=not heal,isHeal=heal==true,finalDelta=value},at)
end
local function skill(method,a,t) hook('Character.'..method,a,nil,t) end
p:enable()
hook('BattleController.StartGame',c,nil,0)
mod(actor,enemy,100,0.5)
skill('OnToggleSkillStart',actor,1)
skill('OnSkillStart',actor,1)
mod(actor,enemy,30,1)
mod(twin,enemy,300,1.1)
mod(actor,enemy,40,1.2)
mod(actor,actor,20,1.6,true)
hook('Entity.OnTargetKilled',actor,enemy,1.7)
hook('Entity.OnTargetKilled',actor,enemy,1.7)
hook('Entity.OnTargetKilled',twin,{side=2,instanceUid=5},1.7)
mod(actor,enemy,50,2.1)
local row=p:skillView().rows[1]
assert(row.active and row.damage==120 and row.healing==20 and row.kills==1 and row.peakDps==90)
skill('OnSkillRetriggered',actor,3)
mod(actor,enemy,25,3)
skill('OnSkillFinish',actor,3)
mod(actor,enemy,600,3)
local v=p:skillView(0,1)
assert(v.casts==2 and v.nextOffset==1 and v.rows[1].damage==25 and v.rows[1].seconds==0 and not v.rows[1].avgDps)
row=p:skillView(1,8).rows[1]
assert(row.damage==120 and row.kills==1 and row.avgDps==60 and row.avgHps==10 and row.finishReason=='retrigger')
assert(p:view().damage==1145)
skill('OnSkillStart',twin,4)
mod(actor,enemy,60,4.5)
mod(twin,enemy,70,4.5)
hook('Character.OnFinish',twin,1,5)
assert(p:skillView().rows[1].damage==70 and p:skillView().rows[1].finishReason=='withdraw')
skill('OnSkillStart',actor,5)
samples=1;p:update()
hook('BattleController.OnDestroy',c,nil,6)
v=p:skillView()
assert(v.status=='finished' and v.partial and v.rows[1].finishReason=='battle_end' and not v.rows[1].active)
assert(not v.rows[1].peakDps)

dofile(root..'ui/pages.lua');dofile(root..'builtin/battle/lua/ui_combat_stats.lua')
local state={}
local ui={label=function() return {gameObject={}} end,box=function() return {gameObject={}} end,
  button=function(_,_,_,_,_,label,action) return {go={},click=action,label=label} end,
  active=function(o,v) o.visible=v end,text=function(o,t) o.text=t end}
local pages=DTNEXT_UI_PAGES.new(state,function(v) return v~=nil end)
DTNEXT_UI_COMBAT_STATS(state,ui,{compact=function(v) return v end},pages)
pages:build(0,712,nil,{MiddleLeft=1})
pages:paint('combat-stats');assert(state.combatStatDamage.text:find('占比',1,true))
state.combatStatButtons[2].click()
pages:paint('combat-stats');assert(state.combatStatDamage.text:find('击杀',1,true))
state.combatStatButtons[6].click()
assert(CS.UnityEngine.GUIUtility.systemCopyBuffer:find('"skillId":"sk1"',1,true))

p:disable();denied['Entity.OnTargetKilled']=true;p:enable()
c={levelId='next',isPlaying=true};hook('BattleController.StartGame',c,nil,0)
skill('OnSkillStart',actor,1);assert(p:skillView().rows[1].kills==nil)
p:disable();denied['Character.OnSkillFinish']=true;p:enable()
assert(p.enabled and not p.skillEnabled and hooks['BattleLogger.LogModifier'] and not hooks['Character.OnSkillStart'])
p:disable();assert(next(hooks)==nil)
print('battle skill stats and view regression passed')
