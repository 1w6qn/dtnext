-- Private to the isolated worker. A yield lets Unity finish the current frame;
-- the native main-thread pump resumes this coroutine on its next invocation.
local pack, unpack = table.pack, table.unpack
local create, resume, status = coroutine.create, coroutine.resume, coroutine.status
local traceback = debug.traceback
local task, steps, finished = nil, 0, false
local runtime = {}

function runtime.start(fn)
  assert(not task and not finished, 'worker task has already started')
  assert(type(fn) == 'function', 'worker task must be a function')
  task = create(fn)
end

function runtime.step()
  assert(task and not finished, 'worker task is not running')
  steps = steps + 1
  local result = pack(resume(task))
  if not result[1] then
    finished = true
    error(traceback(task, tostring(result[2])), 0)
  end
  local state = status(task) == 'dead' and 'done' or 'yield'
  if state == 'done' then finished = true end
  -- Keep nils and the original order of the script's return/yield values.
  return state, tostring(steps), unpack(result, 2, result.n)
end

return runtime
