-- Executed only by the separate worker executable, on the Unity main thread.
local U=CS.UnityEngine
assert(U.Application.isBatchMode,'not batch mode')
-- This client strips get_companyName from managed metadata. The native
-- persistent path still proves the company/product used by the real engine.
local company=U.Application.companyName
if company~=nil then assert(company=='DTNextLab_','company isolation failed') end
assert(U.Application.productName=='DTWorker_','product isolation failed')
local persistent=U.Application.persistentDataPath
local normalized=persistent:gsub('\\','/')
assert(normalized:match('/DTNextLab_/DTWorker_/?$'),'persistent path isolation failed: '..normalized)
assert(U.SystemInfo.graphicsDeviceType==U.Rendering.GraphicsDeviceType.Null,'graphics device is active')
local go=U.GameObject('DTNEXT-Owned-Worker-Probe')
assert(go.name=='DTNEXT-Owned-Worker-Probe','native Unity object was not created')
U.Object.DontDestroyOnLoad(go)
go.transform.position=U.Vector3(11,22,33)
local createdFrame=U.Time.frameCount
repeat coroutine.yield('native-object-retained') until U.Time.frameCount>createdFrame
local position=go.transform.position
assert(position.x==11 and position.y==22 and position.z==33,
  'native transform state was lost across engine frames')
local scene=U.SceneManagement.SceneManager.GetActiveScene()
local version=U.Application.unityVersion
U.Object.Destroy(go)
return 'unity-object-probe-v2',version,tostring(U.SystemInfo.graphicsDeviceType),
  persistent,scene.name,string.format('(%.2f, %.2f, %.2f)',position.x,position.y,position.z)
