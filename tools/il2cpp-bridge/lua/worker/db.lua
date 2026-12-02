-- The V079 Unity BSON contract resolver has a shared, non-thread-safe attribute
-- cache. Decode the complete BuffTemplateDB on one native worker and run only
-- the game's async-capable FlatBuffer readers alongside it. Apply every result
-- on the main thread in the original configured table order.
return function(tables, flags)
 local system = CS.System
 local db = CS.Torappu.DB
 local format = db.ConverterFactory.ConverterType
 local clock = system.Diagnostics.Stopwatch
 local started = clock.GetTimestamp()
 local function report(loader, flatBuffers)
  return {loader=loader, flatBuffers=flatBuffers, seconds=(clock.GetTimestamp()-started)/clock.Frequency}
 end

 local buffIndex
 local flatTables = {}
 local flatCount = 0
 local loaderType = typeof(db.DBLoader)
 local banned = loaderType:GetMethod('DebugCheckBanAsyncTable', flags)
 local function arguments(...)
  local values = system.Array.CreateInstance(typeof(system.Object), select('#', ...))
  for i=1,select('#', ...) do values:SetValue(select(i, ...), i-1) end
  return values
 end
 if CS.UnityEngine.SystemInfo.processorCount > 1 and banned then
  for i=0,tables.Length-1 do
   local t = tables[i]
   if t.inited then buffIndex = nil; break end
   if t.enableAsyncLoad and not t.requireConfig.bypass and not banned:Invoke(nil, flags, nil, arguments(t), nil) then
    local encoding = t:GetConfig().convertType
    if t:GetType() == typeof(CS.Torappu.Battle.BuffTemplateDB) and encoding == format.UNITY_SERIALIZER_BSON then
     buffIndex = i
    elseif encoding == format.FLAT_BUFFER then
     flatTables[i] = true
     flatCount = flatCount + 1
    end
   end
  end
 end
 if not buffIndex or flatCount == 0 or tables.Length <= system.Convert.ToInt32(format.UNITY_SERIALIZER_BSON) then
  assert(db.DBLoader.LoadTablesSync(true,false), 'native synchronous DB loader failed')
  return report('synchronous', 0)
 end

 local converters = system.Array.CreateInstance(typeof(db.IConverter), tables.Length)
 local create = loaderType:GetMethod('_CreateAsyncLoadRequest', flags)
 local function request(t)
  return create:Invoke(nil, flags, nil, arguments(t, converters), nil)
 end
 local buff = request(tables[buffIndex])
 local taskType = loaderType:GetNestedType('AsyncLoadTask', flags)
 local work = system.Array.CreateInstance(buff:GetType(), 1)
 work:SetValue(buff, 0)
 local task = system.Activator.CreateInstance(taskType)
 taskType:GetMethod('StartWork', flags):Invoke(task, flags, nil, arguments(work), nil)

 local prepared = {}
 local resultType = typeof(db.AbstractTable):GetNestedType('AsyncLoadResult', flags)
 local function decode()
  for i=0,tables.Length-1 do
   if flatTables[i] then
    local item = request(tables[i])
    local result = system.Activator.CreateInstance(resultType)
    result.data = assert(item.handler:Deserialize(item.data), 'native FlatBuffer table is empty')
    prepared[i] = {handler=item.handler, result=result}
   end
  end
  local getResult = taskType:GetMethod('TryGetNextResult', flags)
  local values = system.Array.CreateInstance(typeof(system.Object), 2)
  local nextPump = clock.GetTimestamp()
  while not getResult:Invoke(task, flags, nil, values, nil) do
   system.Threading.Thread.Sleep(2)
   local now = clock.GetTimestamp()
   if now >= nextPump then
    nextPump = now + clock.Frequency / 60
    coroutine.yield('load-native-db')
   end
  end
  local result, handler = values[0], values[1]
  assert(system.Object.ReferenceEquals(handler, buff.handler), 'native BuffTemplateDB request differs')
  assert(result and result.exception == nil, tostring(result and result.exception))
  assert(result.data ~= nil, 'native BuffTemplateDB is empty')
  prepared[buffIndex] = {handler=handler, result=result}
 end
 local ok, err = pcall(decode)
 if not ok then taskType:GetMethod('Abort', flags):Invoke(task, flags, nil, nil, nil) end
 taskType:GetMethod('Dispose', flags):Invoke(task, flags, nil, nil, nil)
 if not ok then error(err, 0) end

 local finish = typeof(db.AbstractTable):GetNestedType('IAsyncLoadRequest', flags):GetMethod('Finish', flags)
 for i=0,tables.Length-1 do
  local t, row = tables[i], prepared[i]
  if row then
   assert(finish:Invoke(row.handler, flags, nil, arguments(row.result), nil), 'native DB finish failed: '..t:GetType().Name)
  elseif not t.requireConfig.bypass then
   assert(db.DBLoader.LoadTable(t), 'native DB load failed: '..t:GetType().Name)
  end
 end
 return report('parallel-buff-flatbuffers', flatCount)
end
