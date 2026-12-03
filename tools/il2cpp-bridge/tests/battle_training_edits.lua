local root='tools/il2cpp-bridge/lua/'
for _,f in ipairs({'builtin/battle/lua/trainer_combat.lua','runtime/plugins/manager.lua','ui/overlay.lua'}) do
  assert(loadfile(root..f))
end
local B=dofile(root..'runtime/battle/core.lua')
local c,ally,enemy
B.context=function() return c end
B.privateAccess=function() end
B.register=function(m) return m end
DTNEXT_TRAINER={adapters={},allies=function(_,_,visit) visit(ally) end}
local side={ALLY=1,ENEMY=2}
CS={Torappu={Battle={SideType=side},MotionMode={WALK=0,FLY=1},
  GridPosition=function(row,col) return {row=row,col=col} end}}
local call={buff=0,spawn=0,switch=0,mark=0}
ally={uniqueId=12,data={charId='char_test'},AddBuffById=function(self,key,source,ability,bb)
  assert(self==source and ability==nil and bb==nil); call.buff=call.buff+1
  return key=='known' and {} or nil
end}
enemy={uniqueId=72,data={key='enemy_test',name='test'},side=side.ENEMY,isAlive=true,SwitchSide=function(self,new)
  assert(new==side.ALLY); call.switch=call.switch+1; self.side=new
end}
local scheduler={m_enemyMap={ContainsKey=function(_,key) return key=='enemy_test' end},
  m_managedWaveEnemies={[0]=enemy,Count=1},
  SpawnEnemyNpc=function(_,key,a,b,motion,unharmful,alwaysKilled,alias,offset)
    assert(key=='enemy_test' and a.row==0 and a.col==1 and b.row==2 and b.col==3)
    assert(motion==1 and unharmful and not alwaysKilled and alias=='' and not offset)
    call.spawn=call.spawn+1; return {uniqueId=80}
  end,
  MarkEnemyKilled=function(_,unit,unmanage)
    assert(unit==enemy and unit.side==side.ALLY and unmanage); call.mark=call.mark+1
  end}
local map={CheckPassable=function(_,_,p) return p.row<4 and p.col<4 end,
  CheckReachable=function() return true end}
local function battle()
  return {isPlaying=true,isFinished=false,isOnline=false,isMultiActivePlayers=false,isAutoReplayOn=false,
    gameMode={gameModeType=0},unitManager={enemies={[0]=enemy,count=1}},map=map,scheduler=scheduler}
end
local service={enabled=true,ready=true,synced=true,localLicense=true,endpoint='http://127.0.0.1:8443',
  owner={networkConfig={gameServerUrl='http://127.0.0.1:8443'}}}
DTNEXT_PLUGINS={['local-service']=service}
local m=dofile(root..'builtin/battle/lua/battle_training.lua')
c=battle()
assert(not m:action('buffUnit','#12 known'))
m.enabled=true; service.synced=false
assert(not m:action('buffUnit','#12 known'))
service.synced=true; c.isOnline=true
assert(not m:action('spawnEnemy','enemy_test 0 1 2 3 fly'))
c.isOnline=false; c.isMultiActivePlayers=true
assert(not m:action('convertEnemy','#72'))
c.isMultiActivePlayers=false; c.isAutoReplayOn=true
assert(not m:action('convertEnemy','#72'))
c.isAutoReplayOn=false; c.gameMode.gameModeType=15
assert(not m:action('convertEnemy','#72'))
c.gameMode.gameModeType=0; service.owner.networkConfig.gameServerUrl='https://official.invalid'
assert(not m:action('buffUnit','#12 known'))
assert(call.buff+call.spawn+call.switch==0)
service.owner.networkConfig.gameServerUrl=service.endpoint
assert(not m:action('buffUnit','#100 known') and call.buff==0)
assert(not m:action('buffUnit','#12 unknown') and call.buff==1)
assert(m:action('buffUnit','char_test known'):find('#12',1,true) and call.buff==2)
assert(not m:action('spawnEnemy','not_loaded 0 1 2 3 fly') and call.spawn==0)
assert(not m:action('spawnEnemy','enemy_test 0 1 0 1 fly') and call.spawn==0)
assert(not m:action('spawnEnemy','enemy_test 0 1 5 3 fly') and call.spawn==0)
assert(m:action('spawnEnemy','enemy_test 0 1 2 3 fly'):find('#80',1,true) and call.spawn==1)
local result,list=m:action('convertEnemy','#0')
assert(not result and list:find('#72',1,true) and call.switch==0)
assert(m:action('convertEnemy','#72') and call.switch==1 and call.mark==1)
assert(not m:action('convertEnemy','#72') and call.switch==1 and call.mark==1)
m.editCount=32
assert(not m:action('buffUnit','#12 known'))
c=battle()
assert(m:action('buffUnit','#12 known') and m.editCount==1)
print('battle training native call contract checks passed')
