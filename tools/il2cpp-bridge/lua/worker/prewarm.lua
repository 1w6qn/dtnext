local function publish(path, data)
 local out = assert(io.open(path..'.partial', 'wb'))
 assert(out:write(data)); assert(out:close()); assert(os.rename(path..'.partial', path))
end
publish(prewarmRoot..'/ready.json', string.format(
 '{"schemaVersion":1,"phase":"ready","session":"%s","dbProfile":"%s","configured":%d,"retained":%d,"initialized":%d}',
 prewarmToken, workerDbProfile, configuredDbCount, #retainedDbTypes, ready))

local file
repeat
 file = io.open(prewarmRoot..'/dispatch.bin', 'rb')
 if not file then
  CS.System.Threading.Thread.Sleep(10)
  coroutine.yield('await-prepared-request')
 end
until file
local bytes = assert(file:read(prewarmMaxBytes + 1)); assert(file:close())
local header = 'DTNEXT-REPLAY-1\n'
assert(#bytes <= prewarmMaxBytes and bytes:sub(1, #header) == header, 'invalid prepared replay envelope')
local cursor = #header + 1
local function field()
 local tail = assert(bytes:find('\n', cursor, true), 'missing prepared field')
 assert(tail-cursor <= 8, 'invalid prepared field length')
 local length = bytes:sub(cursor, tail-1)
 assert(length:match('^%d+$') and tostring(tonumber(length)) == length, 'invalid prepared field length')
 length = tonumber(length)
 assert(tail+length <= #bytes, 'truncated prepared field')
 cursor = tail+length+1
 return bytes:sub(tail+1, tail+length)
end
local session, hash = field(), field()
local stage, level, scene = field(), field(), field()
local journal, players, ticks, predefined = field(), field(), tonumber(field()), field()
assert(session == prewarmToken and #hash == 64 and hash:match('^[0-9a-f]+$'), 'wrong prepared request identity')
assert(cursor == #bytes+1 and ticks and ticks == math.floor(ticks) and ticks >= 4 and ticks <= prewarmTickCap,
       'invalid prepared tick budget')
assert(predefined == '0' or predefined == '1', 'invalid prepared squad source')
scene = scene ~= '' and scene or nil
predefined = predefined == '1'

-- Record the actual arguments used below. The host checks these bytes against
-- its validated bindings before passing the probe to the ordinary score path.
local fields = {session, hash, stage, level, scene or '', journal, players, tostring(ticks), predefined and '1' or '0'}
for i, value in ipairs(fields) do fields[i] = tostring(#value)..'\n'..value end
publish(prewarmRoot..'/input-witness.bin', header..table.concat(fields))
local report = runWorkerBattle(stage, level, scene, journal, players, prewarmRoot..'/native-result.json', ticks, predefined)
assert(type(report) == 'string', 'missing native replay result')
return report..'\nsessionRequestSha256='..hash
