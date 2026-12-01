local probe=require('probe')
local id='local-airl-probe'
local M={}
function M:start()
  local ok,result=pcall(probe.run)
  self.lines=ok and result or {'Probe unavailable: reflection threw an error.'}
  if dtnext and dtnext.emit then
    for _,line in ipairs(self.lines) do pcall(dtnext.emit,id,'status',line) end
  end
end
function M:panel()
  return {title='AIRL diagnostics',lines=self.lines or {'Not started.'}}
end
function M:stop()
  self.lines=nil
end
return M
