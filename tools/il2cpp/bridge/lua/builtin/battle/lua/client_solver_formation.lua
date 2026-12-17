local Context=assert(DTNEXT_CONTEXT)
-- Explicit squad-page edits only. Loading the navigation helpers does not enable MAA.
local B,N=DTNEXT_BATTLE,DTNEXT_MAA_NAVIGATION
local F={}
local function optional(id)
  assert(id==nil or type(id)=='string','invalid native identifier')
  if id~='' then return id end
end
local function expect(op,field,value)
  assert(op[field]==value,op.charId..' #'..op.instId..' '..field..' mismatch')
end

-- roster.rs omits initial badges, which have no combat effect.
function F.effectiveEquip(id,level)
  id=optional(id)
  if not id then
    assert(level==nil or level==0,'module level without module')
    return nil,0
  end
  local found,info=N.staticData(CS.Torappu.UniEquipDB).equipDict:TryGetValue(id)
  assert(found and info and info.uniEquipId==id,'unknown native module: '..id)
  local kind=assert(B.enum(info.type),'unrecognized module type')
  if kind==B.enum(CS.Torappu.UniEquipType.INITIAL) then
    assert(level==1,'invalid initial badge level')
    return nil,0
  end
  assert(kind==B.enum(CS.Torappu.UniEquipType.ADVANCED) and level and level>0,'invalid module')
  return id,level
end
local function verifyEquip(op,id,equips)
  id=optional(id)
  local level=0
  if id then
    local found,entry=equips:TryGetValue(id)
    assert(found and entry.locked==false and entry.hide==false,op.charId..' module unavailable')
    level=entry.level
  end
  local effective,rank=F.effectiveEquip(id,level)
  assert(effective==optional(op.uniequipId),op.charId..' module mismatch')
  expect(op,'uniequipLevel',rank)
end
local function verifySkill(op,skills,base)
  local index=op.skillIndex
  local count=skills.Length
  if index==-1 then
    assert(not optional(op.skillId) and op.skillLevel==0,'invalid empty skill')
    for i=0,count-1 do assert(skills[i].unlock==false,op.charId..' has an unlocked skill') end
    return
  end
  assert(index>=0 and index<count and index%1==0,op.charId..' skill slot unavailable')
  local skill=skills[index]
  assert(skill.unlock==true and optional(skill.skillId),op.charId..' skill unavailable')
  expect(op,'skillId',skill.skillId)
  expect(op,'skillLevel',base+skill.specializeLevel)
end
local function verifyStats(op,model)
  expect(op,'charId',model.charId)
  expect(op,'phase',B.enum(model.evolvePhase))
  expect(op,'level',model.level)
  expect(op,'potentialRank',model.potentialRank)
end
local function roster(plan,buildCards)
  local wanted,rows={},{}
  assert(#plan.squad>=1 and #plan.squad<=12,'requires 1 to 12 owned operators')
  for i,op in ipairs(plan.squad) do
    assert(not wanted[op.instId],'duplicate operator instance')
    wanted[op.instId]=i
  end
  N.eachOwned(nil,function(player) return wanted[player.instId] end,function(key,player,storedKey)
    assert(tonumber(storedKey)==key,'operator instance key mismatch')
    local i=wanted[key]
    local op=plan.squad[i]
    verifyStats(op,player)
    local tmpl=optional(player.currentTmpl)
    assert(tmpl==optional(op.tmplId),op.charId..' active form mismatch')
    local favor=CS.Torappu.FavorDB.instance:GetFavorData(player.favorPoint)
    expect(op,'favorPercent',favor.percent)
    expect(op,'favorBattlePhase',favor.battlePhase)
    verifySkill(op,player:GetCurSkills(),player.mainSkillLvl)
    local equip=optional(player:GetEquipId(tmpl))
    verifyEquip(op,equip,equip and player:GetEquips(tmpl))
    rows[i]={key=key,op=op,skillId=optional(op.skillId),equipId=equip,favorPoint=player.favorPoint,
      card=buildCards and N.ownedCard(key,player) or nil}
  end)
  for i,op in ipairs(plan.squad) do assert(rows[i],op.charId..' instance not owned') end
  return rows
end
-- Inspect the carried skill and module on the slot itself. A fresh roster card
-- alone would only prove what the player owns, not what the squad will use.
local function verifyMember(row,member)
  local op,card=row.op,member.cardModel
  assert(member:IsEmpty()==false and member.isPredefined==false and card.chrInstId==row.key,
    op.charId..' squad instance mismatch')
  verifyStats(op,card)
  assert(optional(member.currentTmpl)==optional(op.tmplId) and optional(card.tmplId)==optional(op.tmplId),
    op.charId..' squad form mismatch')
  assert(card.basicCharInfo.favorPoint==row.favorPoint,op.charId..' squad trust mismatch')
  local index=member.skillIndex
  assert(index==op.skillIndex or (op.skillIndex==-1 and index==0),op.charId..' carried skill mismatch')
  verifySkill(op,card.skills,card.mainSkillLvl)
  verifyEquip(op,member.equipId,card.equips)
end
function F.verifyRoster(plan,slots)
  local selection={rows=roster(plan,false),verifyMember=verifyMember}
  return N.new():verifyMembers(selection,slots,slots.Length,true)
end

local function formation(plan,team,write)
  local solver=DTNEXT_CLIENT_SOLVER
  solver.localSession()
  assert(not solver.active() and not Context.enabled('maa'),'another client task owns the squad')
  assert(type(team)=='number' and team%1==0 and team>=1 and team<=4,'team must be 1..4')
  local nav=N.new()
  local ctx,err=nav:snapshot()
  assert(ctx and ctx.screen=='squad',err or 'open the target normal practice squad page')
  DTNEXT_CLIENT_SOLVER_PLAN.validate(plan,ctx.stageId,ctx.difficulty,CS.UnityEngine.Application.version)
  local selection=nav:resolveStage({stage_name=plan.stageId,difficulty=plan.difficulty,exactStage=true})
  assert(selection.stage.canPractice==true,'practice unavailable')
  selection.squadIndex=team
  local _,bean,group,squad,members,length=nav:squadContext(selection,ctx)
  assert(bean.currentFriendAssist==nil and not B.get(group.assistCharModel,'assistChar'),'remove support before forming')
  local limit=selection.stage.maxSlot
  selection.maximum=math.min(length,limit==-1 and 12 or limit)
  local pageLimit=B.number(B.get(B.get(bean,'m_squadMaxNumInfo'),'squadMaxMemberCount'))
  if pageLimit and pageLimit>0 then selection.maximum=math.min(selection.maximum,pageLimit) end
  assert(#plan.squad<=selection.maximum,'squad exceeds native slot limit')
  for i=0,length-1 do
    if i<#plan.squad or not members[i]:IsEmpty() then
      assert(group:CheckIfSquadSlotLocked(squad,i)==false and
        (members[i]:IsEmpty() or members[i].isPredefined==false),'locked or predefined squad slot')
    end
  end
  selection.rows=roster(plan,write)
  selection.verifyMember=verifyMember
  if write then
    selection.autoSquad,selection.noAssist=true,true
    local ticket={}
    local status,message=nav:editSquad(selection,ctx,ticket)
    assert(status=='pending' and (ticket.selected or ticket.applied),message)
    return ticket.selected and 'formation_selected' or 'formation_pending',message
  end
  assert(group.selectedIndex==team-1,'selected squad changed')
  nav:verifyMembers(selection,members,length,true)
  local active=bean.currentSquad
  if active~=members then nav:verifyMembers(selection,active,active.Length,true) end
  if bean.allowStartBattle~=true or bean.isSquadValid~=true then
    return 'formation_pending','native squad validation is not ready'
  end
  return 'formation_ready'
end
local function run(plan,team,write)
  local ok,status,reason=pcall(formation,plan,team,write)
  if not ok then reason=tostring(status); status='blocked' end
  return {status=status,planId=B.get(plan,'planId'),team=team,reason=reason}
end
function F.apply(plan,team) return run(plan,team,true) end
function F.check(plan,team) return run(plan,team,false) end
DTNEXT_CLIENT_SOLVER_FORMATION=F
return F
