-- A sealed candidate has no fallback policy. Only a matching native log advances it.
local B=DTNEXT_BATTLE
local Q={}
local facing={up=0,right=1,down=2,left=3}
local opcode={deploy=0,stageDeploy=0,retreat=1,skill=2}
local crateId='trap_001_crate'
local function number(value) return B.number(value) or B.enum(value) end
local function check(member,field,actual)
  local expected=member[field]
  if actual=='' then actual=nil end
  if expected=='' then expected=nil end
  if actual~=expected then
    error(('%s %s mismatch: expected %s, actual %s'):format(member.charId,field,tostring(expected),tostring(actual)),0)
  end
end
function Q.validate(plan,stage,difficulty,version)
  assert(type(plan.planId)=='string' and #plan.planId==64 and plan.planId:match('^%x+$'),'invalid plan ID')
  assert(plan.stageId==stage and plan.difficulty==difficulty and (difficulty==1 or difficulty==2),
    'plan stage or difficulty mismatch')
  assert(type(version)=='string' and version==plan.clientVersion,'plan client version mismatch')
  assert((plan.goal=='clear' or plan.goal=='perfect') and plan.maxLife>0,'unsupported plan goal')
  assert(plan.windowTicks>=1 and plan.windowTicks<=120 and plan.windowTicks%1==0,'invalid plan window')
  assert(#plan.squad>=1 and #plan.squad<=12 and #plan.actions<=128,'unsupported plan size')
  local members,deployed,at={},{},0
  for _,member in ipairs(plan.squad) do
    assert(not members[member.charId],'ambiguous plan character')
    members[member.charId]=member
  end
  for i,action in ipairs(plan.actions) do
    local member=members[action.charId]
    assert(member or (action.type=='stageDeploy' and action.charId==crateId),'unknown character at action '..i)
    assert(action.at>=at and action.at<math.huge,'invalid time at action '..i)
    at=action.at
    if action.type=='stageDeploy' then
      assert(action.charId==crateId and action.direction=='up' and action.row%1==0 and action.col%1==0
        and action.cost>=0,'invalid stage device at action '..i)
    elseif action.type=='deploy' then
      assert(not deployed[action.charId] and facing[action.direction] and action.row%1==0 and action.col%1==0,
        'invalid deployment at action '..i)
      deployed[action.charId]=action
    else
      local tile=deployed[action.charId]
      assert(tile and (action.row==nil or action.row==tile.row) and (action.col==nil or action.col==tile.col),
        'missing or mismatched deployment at action '..i)
      if action.type=='retreat' then
        deployed[action.charId]=nil
      else
        assert(action.type=='skill' and member.skillIndex>=0
          and (not action.skillId or action.skillId==member.skillId),'invalid skill at action '..i)
      end
    end
  end
end

-- Input slots carry account instance IDs. The controller instead uses per-battle
-- unique IDs, and exposes the effective skill, trust phase and equipment.
local function checkCharacter(member,data,formation)
  assert(data.isToken==false and data.isPredefined==false and data.isAssistChar==false,
    'expected an owned operator: '..member.charId)
  check(member,'tmplId',data.tmplId)
  check(member,'level',number(data.level))
  check(member,'phase',number(data.evolvePhase))
  check(member,'potentialRank',number(data.potentialRank))
  check(member,'favorBattlePhase',number(data.favorBattlePhase))
  local index=number(data.mainSkillIndex)
  if member.skillIndex~=-1 or index~=0 then check(member,'skillIndex',index) end
  local skill=data.mainSkill
  if member.skillIndex==-1 then
    assert(not skill or skill.isValid==false,'unexpected skill: '..member.charId)
  else
    check(member,'skillId',skill and skill.skillId)
    check(member,'skillLevel',skill and number(skill.level))
  end
  local queries=data.uniEquipQueries
  local count=queries and number(queries.Count) or 0
  assert(count<=1,'multiple native modules: '..member.charId)
  local id,level=nil,0
  if count==1 then
    local equip=queries[0]
    id,level=formation.effectiveEquip(equip.key,number(equip.level))
  end
  check(member,'uniequipId',id)
  check(member,'uniequipLevel',level)
end
function Q.verify(plan,c,host,operations)
  local formation=assert(DTNEXT_CLIENT_SOLVER_FORMATION,'roster reader unavailable')
  local input=host.input
  assert(CS.UnityEngine.Application.version==plan.clientVersion,'plan client version changed')
  assert(input.stageInfo.levelId==plan.levelId,'plan level ID mismatch')
  assert(input.isPredefinedSquad==false and input.stageInfo.canPractice==true
    and input.stageInfo.isPredefineFlag==false,'plan requires a normal practice')
  assert(number(c.maxLifePoint)==plan.maxLife,'maximum life differs from plan')
  assert(formation.verifyRoster(plan,input.squadLocalData),'entry squad mismatch')
  local players=c.playerDataList
  assert(number(players.Count)==1 and players[0].playerSide==c.playerSide,'unexpected native player side')
  local chars=players[0].characters
  assert(number(chars.Length)==#plan.squad,'native squad size mismatch')
  local expected,ids,used={},{},{}
  for _,member in ipairs(plan.squad) do expected[member.charId]=member end
  for i=0,#plan.squad-1 do
    local data=chars[i]
    local member=assert(expected[data.id],'unexpected native operator '..tostring(data.id))
    checkCharacter(member,data,formation)
    local uid=assert(number(data.uniqueId),'missing native operator ID')
    assert(not used[uid],'duplicate native operator ID')
    ids[data.id],used[uid],expected[data.id]=uid,true,nil
  end
  for i,operation in ipairs(operations) do
    if plan.actions[i].type=='stageDeploy' then
      assert(operation.stageCard and operation.charId==crateId and not used[operation.uid],
        'invalid stage device identity at action '..i)
    else
      assert(ids[operation.charId]==operation.uid,'native operator ID changed at action '..i)
    end
  end
  return ids
end

function Q.target(c,cmd)
  local units,side=c.unitManager.characters,c.playerSide
  -- Torappu.UnorderedArray exposes the occupied prefix as lowercase count.
  local n=assert(number(units.count or units.Count or units.Length),'native character count unavailable')
  for i=0,math.min(n,2048)-1 do
    local u=units[i]
    if u and u.isAlive and u.data and u.data.uniqueId==cmd.uid and u.data.id==cmd.charId
        and (u.playerSide==side or CS.System.Object.ReferenceEquals(u.playerSide,side)) then
      local pos=u.gridPosition or u.rootTile
      if pos and pos.row==cmd.row and pos.col==cmd.col then return u end
    end
  end
end

local function findCard(c,uid,charId)
  local cards=c:GetDeck(c.playerSide).cards
  for i=0,(cards.Count or cards.Length)-1 do
    local card=cards[i]
    if card and card.uniqueId==uid and card.data.id==charId then return card end
  end
end
-- 关卡装置不在自有编队内，按本局牌组重新绑定，不能套用上一局 UID。
local function stageCard(c,action)
  local cards=c:GetDeck(c.playerSide).cards
  local selected
  for i=0,(cards.Count or cards.Length)-1 do
    local card=cards[i]
    if card and card.data.id==crateId and card.readyToSpawn then
      assert(number(card.cost)==action.cost,'stage device cost differs from plan')
      if not selected or card.uniqueId<selected.uniqueId then selected=card end
    end
  end
  return selected
end
local function ready(c,cmd)
  if cmd.op==0 then
    local card=findCard(c,cmd.uid,cmd.charId)
    return card and card.readyToSpawn and card.cost<=c:GetCost(c.playerSide)
      and card:CheckBuildable(c.map:GetTile(cmd.row,cmd.col),true,true,false)
  end
  local u=Q.target(c,cmd)
  if not u then return false end
  if cmd.op==1 then return B.get(u,'manuallyWithdrawable',B.get(u,'withdrawable'))==true end
  return u.skill and u.skill:IsOpTriggerable(c.playerSide)
end
function Q.bind(j,c,host)
  local plan=j.plan
  local ids=Q.verify(plan,c,host,j.operations)
  assert(number(c:GetLifePoint(c.playerSide))==plan.maxLife,'initial life differs from plan')
  for i,action in ipairs(plan.actions) do
    if opcode[action.type]==0 then
      assert(action.row>=0 and action.row<c.map.height and action.col>=0 and action.col<c.map.width
        and c.map:GetTile(action.row,action.col),'invalid native tile at action '..i)
    end
  end
  local deployed={}
  local function step(tick)
    local i=#j.operations+1
    local action=plan.actions[i]
    if not action then return end
    local now=assert(B.time(c),'native play time unavailable')
    if now<action.at then return end
    local delta=B.number(B.get(CS.Torappu.Battle.BattleController,'deltaPlayTime',B.get(c,'deltaPlayTime')))
    assert(delta and delta>0,'native frame duration unavailable')
    local latest=action.at+plan.windowTicks*delta
    assert(now<=latest,'missed native time window at action '..i)
    local tile=opcode[action.type]==0 and action or deployed[action.charId]
    local uid=ids[action.charId]
    local device=action.type=='stageDeploy'
    if device then
      local card=stageCard(c,action)
      if not card then return end
      uid=assert(number(card.uniqueId),'missing device identity')
    end
    local cmd={op=opcode[action.type],uid=uid,charId=action.charId,stageCard=device or nil,
      tick=tick,row=tile.row,col=tile.col,facing=facing[action.direction],actionIndex=i,
      plannedTime=action.at,submittedTime=now,latestTime=latest}
    if ready(c,cmd) then return cmd end
  end
  local function confirm(cmd)
    assert(cmd.timestamp>=cmd.submittedTime and cmd.timestamp<=cmd.latestTime,
      'native action timestamp outside plan window at action '..cmd.actionIndex)
    if cmd.op==0 and not cmd.stageCard then deployed[cmd.charId]=cmd
    elseif cmd.op==1 then deployed[cmd.charId]=nil end
  end
  local function requiredCost(charId)
    return B.number(B.get(findCard(c,ids[charId],charId),'cost'))
  end
  return {step=step,confirm=confirm,requiredCost=requiredCost}
end
DTNEXT_CLIENT_SOLVER_PLAN=Q
return Q
