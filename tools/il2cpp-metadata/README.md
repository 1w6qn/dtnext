# il2cpp-metadata

平台无关的 Unity IL2CPP 元数据核心：**不启动游戏**就能读取、查询
`global-metadata.dat`，把类型/方法/字段/参数的名字、token 与成员区间还原出来；
再叠加 `GameAssembly.dll` 的 PE 解析与注册表定位，**离线**得到字段偏移、字段/参数
的类型名与方法代码 RVA。

这是「独立实现 il2cpp-bridge（动态读写游戏数据、函数）」的前两个里程碑：
离线可验证的类型表 + 二进制绑定层。真正的 `read_field` / `write_field` /
`runtime_invoke` 还需要进程内注入，见路线图。

当前支持的元数据版本：**29**（Unity 2021.2–2022.3 一系）。明日方舟 PC 客户端实测为 29。

历史版本导出可用于跨版本查阅。2026-11-27 查询时，目录列有 25 个 `.cs` 文件，覆盖 2.0.11 至 2.7.81。[明日方舟 IL2CPP 历史版本目录（OpenList）](https://openlist.jiellll1219.qzz.io/il2cpp%E8%BF%87%E5%BE%80%E7%89%88%E6%9C%AC/arknights_il2cpp)

## 用法

```powershell
# 默认读取官方客户端路径，也可以用 --metadata 或 IL2CPP_METADATA 指定
cargo run -q -p il2cpp-metadata -- info
cargo run -q -p il2cpp-metadata -- sections
cargo run -q -p il2cpp-metadata -- images
cargo run -q -p il2cpp-metadata -- types --filter PlayerData --limit 20
cargo run -q -p il2cpp-metadata -- type Torappu.PlayerData
cargo run -q -p il2cpp-metadata -- type Torappu.PlayerData --json
cargo run -q -p il2cpp-metadata -- methods --type Torappu.PlayerData --filter Init
cargo run -q -p il2cpp-metadata -- fields --type Torappu.PlayerData --filter m_
cargo run -q -p il2cpp-metadata -- strings --filter IL2CPP --limit 20
cargo run -q -p il2cpp-metadata -- dump --out tmp/types.json --limit 2000

# 绑定二进制（--dll 或 IL2CPP_DLL），额外输出字段偏移、类型名、方法 RVA
$dll = "D:\Game\Hypergryph Launcher\games\Arknights\GameAssembly.dll"
cargo run -q -p il2cpp-metadata -- registrations --dll $dll
cargo run -q -p il2cpp-metadata -- type Torappu.PlayerData --dll $dll

# 导出表：进程内桥注入后要用的 il2cpp C API
cargo run -q -p il2cpp-metadata -- exports --dll $dll --filter il2cpp_ --limit 10
cargo run -q -p il2cpp-metadata -- api --dll $dll        # 35 个桥 API 是否齐全

# 运行时（进程外）：列模块 / 按 RVA 或绝对地址读内存 / 按字段偏移读
$pid = (Get-Process Arknights).Id
cargo run -q -p il2cpp-metadata -- runtime --pid $pid                       # 列模块
cargo run -q -p il2cpp-metadata -- runtime --pid $pid --module GameAssembly.dll --rva 0x7ee0630 --len 64
cargo run -q -p il2cpp-metadata -- runtime --pid $pid --address 0x7ff6abcdef00 --len 32
cargo run -q -p il2cpp-metadata -- runtime --pid $pid --dll $dll \
    --field-class Torappu.PlayerData --field m_data --object 0x... --len 8      # 读字段
cargo run -q -p il2cpp-metadata -- runtime --pid $pid --dll $dll --writable \
    --field-class Torappu.PlayerData --field m_logToken --object 0x... --write 0011223344556677
```

所有子命令都支持 `--json`（`dump` 直接输出 JSON 文件）。

按「字段/返回值的解析后类型名」反查（需要 `--dll`）：

`powershell
cargo run -q -p il2cpp-metadata -- find-fields  --contains UITextSlider --dll $dll
cargo run -q -p il2cpp-metadata -- find-fields  --contains PlayerData   --dll $dll --limit 100
cargo run -q -p il2cpp-metadata -- find-returns --contains PlayerData   --dll $dll
cargo run -q -p il2cpp-metadata -- find-returns --contains UITextSlider --dll $dll --json
`

## 性能

三个热路径都做过专门优化（2026-11-14，官方 2.7.91、51,811 类型 / 380,278 字段 /
326,501 方法、223 MB `GameAssembly.dll`，release 构建）：

| 命令 | 优化前 | 优化后 |
|---|---|---|
| `find-fields --contains PlayerData --dll` | 225.6 s | **0.22 s** |
| `find-returns --contains PlayerData --dll` | 83.6 s | **0.18 s** |
| `type Torappu.PlayerData --dll` | 0.25 s | **0.18 s** |
| `dump`（全部 51,811 类型） | 慢/内存高 | **0.53 s**，JSON 64.7 MB，内存基本恒定 |
| `registrations --dll` / `api --dll` 等 | — | 0.08–0.18 s |

做了什么：

1. **Il2CppType RVA 反查从线性扫描改成哈希表。** `types` 在 v29 是指针数组，
   原来 `type_index_at_rva` 每次反查都线性扫 133,233 个指针；数组/指针/泛型实参
   每展开一层就扫一遍，`find-fields` 因此要跑几分钟。现在 `RuntimeView::open`
   一次建 `rva -> index` 的 `HashMap`，解析类型名变成 O(1)。
2. **`type_name` 结果缓存。** 同一个 `type_index`（`System.Int32`/`String`/
   `List1` …）会被几十万个字段重复解析；现在按 `type_index` 缓存解析后的字符串，
   `find-fields`/`find-returns` 只对不同的十几万个下标各算一次。
3. **过滤不再逐项分配字符串。** `resolved.to_ascii_lowercase().contains(needle)`
   原来对每个字段分配一个 `String`；改成无分配的
   `contains_ignore_ascii_case`（needle 只小写一次）。
4. **`dump` 流式写出。** 原来先构造完整的 `serde_json::Value` 再
   `to_string_pretty`（112 MB 文本 + 数倍峰值内存）；现在逐类型
   `serde_json::to_writer` 写 `BufWriter`，内存恒定，输出是紧凑 JSON。
5. **`[profile.dev.package.il2cpp-metadata] opt-level = 2`**：`cargo run` 不带
   `--release` 时 `find-fields` 也从「分钟级」降到 **0.77 s**，不影响工作区
   其它 crate 的 debug 构建。

建议：批量脚本/反复查询用 `cargo run --release -p il2cpp-metadata`（或直接跑
`target\release\il2cpp-metadata.exe`）；单次随手查询 debug 版已经够快。

## 实测布局（版本 29）

文件头 256 字节 = `sanity: u32` + `version: i32` + 31 个 `(offset: u32, size: u32)`：

```text
stringLiteral, stringLiteralData, string, events, properties, methods,
parameterDefaultValues, fieldDefaultValues, fieldAndParameterDefaultValueData,
fieldMarshaledSizes, parameters, fields, genericParameters,
genericParameterConstraints, genericContainers, nestedTypes, interfaces,
vtableMethods, interfaceOffsets, typeDefinitions, images, assemblies, fieldRefs,
referencedAssemblies, attributeData, attributeDataRange,
unresolvedVirtualCallParameterTypes, unresolvedVirtualCallParameterRanges,
windowsRuntimeTypeNames, windowsRuntimeStrings, exportedTypeDefinitions
```

记录大小：`image=40`、`assembly=64`、`typeDef=92`、`method=32`、`field=12`、
`parameter=12`、`property=20`、`event=24`、`genericContainer=16`、
`genericParameter=16`、`stringLiteral=8`。

`Il2CppTypeDefinition`（92 字节）里第 64 字节那 4 字节在公开资料里没有一致说明
（Cpp2IL 的旧定义算下来是 88 字节）；本项目按实测 92 字节解析，该字段保留为
`TypeDef::reserved`，不参与区间计算。

明日方舟 PC 客户端（2.7.91）的实测规模：

| 项 | 数量 |
| --- | --- |
| 文件大小 | 46,669,332 B |
| 镜像 / 程序集 | 94 / 94 |
| 类型 | 51,811 |
| 方法 | 326,501 |
| 字段 | 380,278 |
| 参数 | 285,223 |
| 属性 / 事件 | 51,541 / 442 |
| 泛型容器 / 泛型参数 | 4,220 / 5,250 |
| 字符串池 | 8,415,368 B |

## 运行时绑定（离线，读 `GameAssembly.dll`）

`src/pe.rs` 解析 PE32/PE32+（明日方舟为 PE32+，image base `0x180000000`），
`src/registry.rs` 在镜像里搜索两张注册表。定位不依赖符号，靠结构不变量：

### `Il2CppMetadataRegistration`（128 字节）

16 个「qword」交替存放计数与指针：genericClasses/genericInsts/genericMethodTable/
types/methodSpecs/fieldOffsets/typeDefinitionSizes/metadataUsages。定位办法：先算
`types.len()` 与 `maxTypeIndex+1`，扫文件里等于该值的 u32，向前回退 80/96 字节
取结构起点，再校验 `fieldOffsetsCount == typeDefSizesCount == types.len()`、
各指针落在镜像内、`types` 数组抽样（指针数组与内联结构都支持）、`Il2CppType`
的 kind 合法（1..=0x21）。

明日方舟 2.7.91 实测：注册表 `file+0x7ede830` / rva `0x7ee0630`，
`typesCount=133233`（指针数组）、`fieldOffsetsCount=typeDefSizesCount=51811`、
`genericClasses=41259`、`genericInsts=33454`、`genericMethodTable=224180`、
`methodSpecs=310291`、`metadataUsages=0`。

### 字段偏移与类型名

- 类型大小：`Il2CppTypeDefinitionSizes`（16 字节：instance/native/static/thread_static），
  实测 `Torappu.PlayerData` 为 instance=80、static=160、native=0xFFFFFFFF。
- 字段偏移：注册表的 `fieldOffsets` 是「按类型展平的 `i32` 数组」，第 i 个类型的
  第 j 个字段偏移 = `fieldOffsets[type.field_start + j]`。实例字段实测
  `m_data=0x20`、`m_charIdInstMap=0x30`、`m_rawData=0x28`；静态/HybridCLR
  `__Hotfix0_*` 字段给的是静态存储偏移（0x0..0x98），落在 `static_fields_size` 内。
- `Il2CppType`（16 字节）：`data: usize` + `bits: u32`（低 16 位 attrs、高 8 位 type）
  + `num_mods`。`typeDefinitionIndex` 按 kind 解释 `data`：CLASS/VALUETYPE 直接是
  TypeDef 下标，SZARRAY/PTR/BYREF 递归，GENERICINST 解析
  `Il2CppGenericClass.type` + `Il2CppGenericInst.type_argv`。实测
  `Dictionary\`2<string, Torappu.PlayerCharacter>` 等泛型签名可正确展开。

### `Il2CppCodeRegistration`（128 字节）与代码生成模块（136 字节）

计数/指针交替：reversePInvoke → genericMethodPointers → genericAdjustorThunks
（只有一个指针，没有计数）→ invokerPointers → unresolvedVirtualCalls →
interopData → windowsRuntimeFactory → codeGenModules。定位办法：扫 8 字节对齐
位置，要求 `u32@+104 == 镜像数`、`codeGenModules@+112` 是合法指针数组，
且数组里大半能解析出 `.dll` 名字的模块。

明日方舟实测：代码注册表 `file+0x731e910` / rva `0x7320710`，
`codeGenModulesCount=94`、`invokerPointersCount=41749`、
`genericMethodPointersCount=223573`、`reversePInvokeWrapperCount=3812`；
能解析出 93 个模块（1 个模块的元数据落在未映射/加密区间）。

模块结构（x64）：`moduleName@0`、`methodPointerCount@8`、`methodPointers@16`、
`adjustorThunks@24/32`、`invokerIndices@40`、`rgctxRanges@64/72`、`rgctxs@80/88`、
`debuggerMetadata@96`、`moduleInitializer@104`、`staticConstructorTypeIndices@112`、
`metadataRegistration@120`、`codeRegistration@128`（本客户端后两项为 0，按可选处理）。

方法指针索引规则（与 Il2CppDumper 一致）：`methodPointers[method.token & 0xFFFFFF - 1]`，
按方法声明类型所属镜像选模块；invoker 同理走模块 `invokerIndices` → 代码注册表
`invokerPointers`。实测 `Torappu.PlayerData::.ctor` → rva `0x226bc20`（`.text` 邻接的
`il2cpp` 可执行段）。

### 导出表与进程内桥 API（`exports` / `api`）

`GameAssembly.dll` 的导出表就是 IL2CPP 的 C API：实测 393 个导出，其中
**241 个 `il2cpp_*`**。进程内桥不需要复刻 `Il2CppClass` 等结构体布局，注入后
`GetModuleHandleW("GameAssembly.dll")` + `GetProcAddress("il2cpp_...")` 直接调用即可。

- `exports` 列出导出（名字、序号、RVA、转发器），`--filter` 过滤。
- `api` 检查桥要用的 35 个 API 是否都在（当前 35/35，含 `il2cpp_class_from_type`、
  `il2cpp_class_value_size`、`il2cpp_class_is_valuetype`、`il2cpp_object_unbox`
  这四个值类型支持用的 API）
  `il2cpp_domain_get` / `il2cpp_class_from_name` / `il2cpp_class_get_field_from_name` /
  `il2cpp_field_get_offset` / `il2cpp_field_get_value` / `il2cpp_field_set_value` /
  `il2cpp_field_static_get_value` / `il2cpp_runtime_invoke` / `il2cpp_thread_attach`）。

实测把 `GameAssembly.dll` `LoadLibrary` 进普通进程后，`GetProcAddress` 返回的偏移与
离线导出表逐个一致（例如 `il2cpp_domain_get` 的 rva `0x4ad3c0`）；有 40 组导出共享
同一个 thunk 地址（链接器 ICF 折叠，如 `il2cpp_image_get_name` 与
`il2cpp_field_get_name` 都是 `0x48d470`），按名字取地址仍然正确。

活体验证（`tests/live_load.rs`）：把 DLL 载入测试进程后，用 `memory::ProcessMemory`
从外部读回同一份结构——模块基址、四个 API 的导出偏移、元数据注册表的
`typesCount=133233` / `fieldOffsetsCount=51811`、`fieldOffsets[3342]` 指针指向的
偏移数组 `[0, 0x10, 0x20, ...]`、`typeDefinitionSizes[3342] = 80/-1/160`——全部与
离线结果一致。这覆盖了「注入后」除「调用 il2cpp API」以外的整条链路；剩下的是
在真实游戏进程里跑通它。

**还没做**：真正注入。`runtime_invoke` / `hook_method` 需要把代码带进目标进程；
官方客户端有 ACE，实测 frida attach 到任何进程都被拒（`VirtualAllocEx` 返回
`0x5`），但 d3dcompiler_47 代理 DLL 这条注入路线有先例（能启动游戏、ACE 未拦），
下一步按「代理 DLL + 命名管道 JSON-RPC」实现。注意把未初始化的 `GameAssembly.dll`
加载进普通进程只能验证导出解析，不能调用 il2cpp API（需要 `il2cpp_init` 已跑完）。

### 进程外读写（`memory.rs`，Windows）

不注入目标进程，用 `OpenProcess` + `ReadProcessMemory` / `WriteProcessMemory`：

- `ProcessMemory::open(pid, writable)`：按需申请 `PROCESS_VM_READ` / `PROCESS_VM_WRITE`，
  `CreateToolhelp32Snapshot` 枚举模块（名字、基址、大小）。
- `module_like("gameassembly.dll")` 拿运行时基址；运行时地址 = 模块基址 + 文件 RVA
  （模块未重定位时成立，重定位后的数据指针按内存里的实际值读）。
- `read_at / read_u32 / read_u64 / read_c_string / write_at`，
  以及 `read_field(object, field_offset, size)` / `write_field`：对象地址 + 离线算出
  的字段偏移，就是「动态读游戏数据」的最小闭环。
- `runtime` 子命令把上面这些暴露成 CLI（见「用法」）；`--write` 走十六进制字节串。

已验证：对测试进程自身，模块枚举、`MZ`/PE 签名、DOS 头与磁盘文件逐字节一致、
只读句柄拒绝写入，4 项集成测试全绿。对**官方客户端**实测 `OpenProcess` 与模块枚举
可行（启动后能看到 77 个模块：`Arknights.exe`、`ArknightsBase.dll`、
`unityplayer.dll` 等），但直接启动 `Arknights.exe`（不经启动器）进程会在十几秒内
退出，`GameAssembly.dll` 加载前就没了，所以**尚未在真实客户端上演示读字段**。

- 方法指针数组允许部分为 0（被裁剪或运行时才注册的方法），因此「有方法定义」
  不等于「有本地代码」；`type --dll` 对这类方法显示 `rva=-`。
- 本客户端的模块头 `metadataRegistration`/`codeRegistration` 字段为 0，所以模块
  与镜像的对应按**模块名 == 镜像名**建立，而不是走那两个指针。
- 还有 4 个镜像的模块结构落在文件里不可映射的区域（加密/裁剪），`modules()` 会少
  于 94；索引对齐用 `CodeGenModule::image_index`，而不是数组下标。
- 这一层仍是**只读离线**：没有进程内存访问，也没有 hook。

## 结构不变量（`Metadata::validate`）

加载时强制、`info` 命令会报告的问题：

1. 每个区段长度必须能整除其记录大小，且整段落在文件内；
2. 每个类型的 `field_start/count`、`method_start/count` 区间必须落在对应数组内；
3. 所有类型的字段/方法计数总和必须等于 `fields`/`methods` 区段记录数；
4. 类型 token 的高字节必须是 `0x02`（TypeDef 表），低 24 位是**在所属镜像内**
   的元数据行号，范围 `1..=image.type_count` 且在同一镜像内不重复。

注意第 4 条：token 行号**不等于**它在 `typeDefinitions` 数组里的顺序。设备上
实测有约 8,000 处 token 逆序（HybridCLR/hotfix 与混淆的产物），所以不能用
`type_start + index` 反推 token，也不能反过来用 token 排序当数组下标。

## 边界（这一层不做什么）

- **不做进程内读写**：字段偏移与方法 RVA 是离线算出来的，真正读/写字段、调用
  方法需要把本 crate 编译进目标进程（或独立进程读远端内存），属于路线图第 3 步。
- **不做 hook**：这个 crate 不碰运行时代码，也没有 `libil2cpp` 的 `Il2CppClass*`
  布局（不同版本字段会变，需要注入后现场校验）。
- **不做签名/混淆还原**：名字与命名空间原样输出（HybridCLR 的 `__Hotfix0_*`
  字段/方法的含义要在运行时看解释器注册表）。
- **不做多版本适配**：只支持 metadata 29 + 本客户端的 x64 布局；版本不是 29 时
  直接报错，不做猜测。
- Windows 上的 `GameAssembly.dll` 用文件偏移解析；没有处理加壳后运行时才解密的
  内存布局，遇到加密区段会跳过而不是猜。

## 测试

```powershell
. .\scripts\env.ps1
cargo test -p il2cpp-metadata
```

- 单元测试（合成最小 metadata）：sanity/version/区段对齐、字符串池、空表。
- 集成测试 `tests/real_metadata.rs`：默认读官方客户端路径，文件不存在时**跳过**；
  校验规模、镜像区间连续、`Torappu.PlayerData` 的字段/方法名、子串查询、
  参数数量与 `parameter_count` 一致、字面量可读率 ≥90%。
- 集成测试 `tests/live_load.rs`：把 `GameAssembly.dll` `LoadLibrary` 进测试进程，再用
  `ProcessMemory` 从**进程外视角**读回模块基址、导出偏移、`typesCount`、
  `fieldOffsets` 指针与偏移数组、`typeDefinitionSizes`，与离线解析逐项对照
  （见下面「活体验证」）。
- 集成测试 `tests/real_binary.rs`（同样缺文件跳过，可用 `IL2CPP_DLL` 指定）：
  校验 PE 头、元数据注册表 rva/计数、代码注册表计数、模块数（≥90）、
  `PlayerData` 的 instance/static 大小与 `m_data`/`m_charIdInstMap` 偏移、
  `.ctor` 方法指针落在可执行区段、`byval_type_index` 能解析回类型全名、`type_rva` 与
  `type_index_at_rva` 能往返（RVA 哈希表与类型名缓存的回归测试）。

当前共 27 项测试（8 单元 + 5 `real_metadata` + 7 `real_binary` + 4 `real_memory`
+ 1 `live_load` + 2 doc-test），本机全绿。

## 路线图

1. ✅ 平台无关核心：`global-metadata.dat` 解析、类型/方法/字段查询（本 crate）。
2. ✅ 离线二进制绑定：PE 解析、两张注册表定位、字段偏移、`Il2CppType` 类型名、
   方法 RVA（本 crate 的 `pe.rs` / `registry.rs`）。
3. ✅ 进程外读写：Windows `OpenProcess` + `Read/WriteProcessMemory`，按
   「模块基址 + RVA」或「对象地址 + 字段偏移」读写（本 crate 的 `memory.rs`）。
4. **下一步**：进程内桥。注入 DLL 后按 `GetProcAddress` 解析已核对的 241 个
   `il2cpp_*` 导出（`exports` / `api` 子命令已能离线核对），提供命名管道
   JSON-RPC：`find_class` / `class_fields` / `read_field` / `write_field` /
   `runtime_invoke` / `hook_method`。注入方式走代理 DLL 路线（d3dcompiler_47
   转发，Stronghold-Protocol 与之前的抓包代理都验证过 ACE 容忍），ACE 风险待实测。
5. 在明日方舟 PC 客户端上验证读写真实字段（官方客户端有 ACE，注入方式届时再评估；
   不经启动器直接启动的客户端会在十几秒内退出，`GameAssembly.dll` 来不及加载）。
