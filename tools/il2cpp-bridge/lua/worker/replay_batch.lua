-- The native scene, controller, journal and player snapshots belong to one run.
-- Decode DB/resource singletons once. Unload each finished scene before building the next.
local results = {}
local previous = workerSessionStart
local longest = 0
for i, case in ipairs(workerCases) do
 if i > 1 then workerPresentation.configure(workerPresentationProfile) end
 local report, name, avg = runWorkerBattle(case.stage, case.level, case.scene, case.journal, case.players, case.path, case.ticks)
 assert(type(report) == 'string' and name and avg, 'incomplete native batch case')
 local now = U.Time.realtimeSinceStartup
 local seconds = now - previous
 results[i] = report .. '\nsessionRequestSha256=' .. case.hash .. '\nsessionCaseSeconds=' .. seconds
 longest = math.max(longest, seconds)
 previous = now
 if i < #workerCases then
  -- Keep completed judgements when the process is unlikely to fit the next case.
  if now - workerSessionStart + 1.5 * longest >= workerSessionBudget - 2 then
   results[i] = results[i] .. '\nsessionYield=time-budget'
   break
  end
  local unloading = assert(U.SceneManagement.SceneManager.UnloadSceneAsync(name), 'native scene unload unavailable')
  U.Object.Destroy(avg)
  while not unloading.isDone do
   assert(U.Time.realtimeSinceStartup - now < 45, 'native battle scene unload timed out')
   coroutine.yield('unload-finished-battle-scene')
  end
 end
end
return table.unpack(results)
