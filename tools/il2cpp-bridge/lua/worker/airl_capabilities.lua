
-- Read-only AIRL capability check in the staged offline Unity worker.
local U=CS.UnityEngine
assert(U.Application.isBatchMode and U.Application.productName=='DTWorker_','not an isolated worker')
assert(U.Application.persistentDataPath:gsub('\\','/'):match('/DTNextLab_/DTWorker_/?$'),
       'persistent path is not isolated')
assert(U.SystemInfo.graphicsDeviceType==U.Rendering.GraphicsDeviceType.Null,'graphics active')
local reflection=CS.System.Reflection.BindingFlags
local flags=CS.System.Enum.ToObject(typeof(reflection),60)
local bridge=typeof(CS.Torappu.AIRL.AIRLBridge)
local loader=typeof(CS.Torappu.AIRL.AIRLBattleLoader)
local function methods(t, wanted)
 local result={}
 local ms=t:GetMethods(flags)
 for i=0,ms.Length-1 do
  local m=ms[i]
  if wanted[m.Name] then
   local params,p={},m:GetParameters()
   for j=0,p.Length-1 do params[#params+1]=p[j].ParameterType.FullName end
   result[#result+1]=m.Name..'('..table.concat(params,',')..')->'..m.ReturnType.FullName
  end
 end
 table.sort(result)
 return table.concat(result,';')
end
local slots={}
for _,name in ipairs({'ManualFrameTick','ManualFrameTickImp','RestartGame','GetGameDataSample','OnGameOver'}) do
 local field=bridge:GetField('__Hotfix0_'..name,flags)
 slots[#slots+1]=name..'='..(field and tostring(field:GetValue(nil)~=nil) or 'absent')
end
local getter=assert(loader:GetMethod('get_plainTextConverter',flags))
local converter=assert(getter:Invoke(nil,flags,nil,nil,nil))
local configured=assert(loader:GetMethod('get_BATTLE_SCENE',flags)):Invoke(nil,flags,nil,nil,nil)
local auto=typeof(CS.Torappu.Battle.AutoChess.AutoChessGameManager)
local enemy=typeof(CS.Torappu.Battle.AutoChess.AutoChessLevelEnemyManager)
return 'dtnext-airl-capabilities-v1',
 'bridge='..methods(bridge,{Start=true,RestartGame=true,ManualFrameTick=true,ManualFrameTickImp=true,_ManualFrameTickImp=true,
   GetGameFixFrameCount=true,GetGameDataSample=true,GetLog=true,OnGameOver=true}),
 'converter='..converter:GetType().FullName,
 'configuredScene='..configured,
 'currentHotfixSlots='..table.concat(slots,';'),
 'autoChessManager='..auto.FullName,
 'autoChessEnemyManager='..methods(enemy,{Init=true,GetRoundEnemies=true,UpdateRoundEnemies=true,GetLevelIdByRound=true,
   GenerateSelfBattleEnemyData=true}),
 'battleStatsProduced=false'
