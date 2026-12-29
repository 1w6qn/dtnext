handlers.task_catalog=function(p)
  fields(p,{})
  return assert(DTNEXT_TASKS,'任务模块未就绪').catalog()
end
handlers.task_propose=function(p)
  fields(p,{capability=true,requestId=true})
  stringValue(p.capability,'capability',48);stringValue(p.requestId,'requestId',64)
  local draft,why=assert(DTNEXT_TASKS,'任务模块未就绪').propose(p.capability,p.requestId)
  if not draft then fail(why) end
  return draft
end
handlers.task_receipts=function(p)
  fields(p,{ticket=true})
  return assert(DTNEXT_TASKS,'任务模块未就绪').receipts(integer(p.ticket,1,2147483647,'ticket'))
end
handlers.capabilities=function(p) fields(p,{}); return {commands=array(A.commands),structured=true,screenshots=false} end
A.commands={}; for name in pairs(handlers) do A.commands[#A.commands+1]=name end; table.sort(A.commands)
function A.dispatch(command,params,manual)
  local handler=handlers[command]
  if not handler then fail('unknown automation command: '..tostring(command)) end
  local args=params or {}
  local result
  if DTNEXT_TASKS then
    result=DTNEXT_TASKS.dispatch(command,args,function() return handler(args) end,manual==true)
  else result=handler(args) end
  return data(result)
end
DTNEXT_AUTOMATION=A
DTNEXT_AUTOMATION_CALL=function(command,params)
  if not DTNEXT_BATTLE or type(DTNEXT_BATTLE.json)~='function' then fail('JSON encoder is not ready') end
  return DTNEXT_BATTLE.json(A.dispatch(command,params))
end
return A
