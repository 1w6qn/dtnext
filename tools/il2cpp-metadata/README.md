# il2cpp-metadata

平台无关的 Unity IL2CPP 元数据核心：**不启动游戏**就能读取、查询
`global-metadata.dat`，把类型/方法/字段/参数的名字、token 与成员区间还原出来；
再叠加 `GameAssembly.dll` 的 PE 解析与注册表定位，**离线**得到字段偏移、字段/参数
的类型名与方法代码 RVA。

进程内功能由 [il2cpp-bridge](../il2cpp-bridge/README.md) 维护。离线查询和导出不需要启动游戏。
示例在仓库根目录的 PowerShell 7 中执行，直接调用 Cargo 前先运行 `. ./scripts/env.ps1`。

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

# 用同一构建的元数据与 DLL 核对覆盖率、导出和查询结果
./dev.ps1 run il2cpp-metadata coverage --dll $dll --json > tmp/coverage.json
./dev.ps1 run il2cpp-metadata coverage --dll $dll --profile tools/il2cpp-bridge/model-members.json --baseline tmp/coverage.json --json
./dev.ps1 run il2cpp-metadata dump --dll $dll --out tmp/bound.json
./dev.ps1 run il2cpp-metadata find-fields --contains UITextSlider --dll $dll
./dev.ps1 run il2cpp-metadata find-returns --contains PlayerData --dll $dll --json
```

离线命令接受 `--json`。使用 `dump` 时文档写入指定文件，标准输出为导出摘要。
不提供 DLL 时导出纯元数据。指定 `--dll` 或设置 `IL2CPP_DLL` 后，文件还包含模块、异常槽位和逐条 `binding`，可查询类型尺寸、父类型、字段类型与偏移、返回值、参数及方法体状态。
Windows 专用的 `runtime` 仅提供文本输出。

## 镜像统计和成员查询

下列命令默认只读取元数据。末行的类型名筛选还需要同一构建的 DLL。

```powershell
./dev.ps1 run il2cpp-metadata stats --limit 10
./dev.ps1 run il2cpp-metadata stats --by namespace --image Assembly-CSharp.dll --namespace Torappu --json
./dev.ps1 run il2cpp-metadata types --image mscorlib.dll --filter System.String
./dev.ps1 run il2cpp-metadata properties --type System.String --filter Length --json
./dev.ps1 run il2cpp-metadata events --image Assembly-CSharp.dll --filter transition
./dev.ps1 run il2cpp-metadata parameters --type System.String --method Substring
./dev.ps1 run il2cpp-metadata parameters --type System.String --contains int --dll $dll --limit 10 --json
```

`stats` 按镜像分组，`--by namespace` 则在每个镜像下按命名空间分组。组按类型数降序排列。`total` 是匹配组数，`totals` 汇总全部匹配组的类型、字段、方法、参数、属性和事件。`--offset` 和 `--limit` 只影响 `items`，`--limit 0` 只看总数。

`types`、`type` 和各成员命令都可用 `--image` 精确指定镜像。类型全名匹配多个定义时，命令列出候选下标并退出。用 `type --index N` 或成员命令的 `--type-index N` 精确选择。N 取自当前文件 `types` 输出的 `index`，与成员数据类型的 `typeIndex` 含义不同。换构建后需重新查找。

- `properties` 返回读写访问器名称，优先用读取方法的返回类型。只写属性取写入方法的最后一个参数。
- `events` 返回 `add`、`remove` 和 `raise` 方法名。未声明的访问器为 `null`。
- `parameters` 的 `--method` 精确匹配方法名并保留所有重载。同一类型内可按 `methodToken` 区分重载，`position` 从 0 开始。
- 成员命令用 `--type` 限定声明类型，用 `--filter` 匹配成员名子串。以上三个新命令加 `--dll` 后显示数据类型名，`--contains` 按该名称筛选。`find-fields` 和 `find-returns` 同样支持组合筛选。子串匹配忽略 ASCII 大小写。

2026-12-16 在下文的 PC v29 样本上，95 个镜像按命名空间拆分为 1,101 组。两种分组的六项合计均与 `info` 一致。52,014 个属性中有 710 个只写属性，全部属性均取得类型下标。

## 读懂覆盖率

`coverage` 对镜像名称、类型名与尺寸、字段类型与偏移、方法返回值与本地方法体、参数类型分别计数。
`resolved` 与 `reasons` 各项之和应等于 `total`。用 `validationIssues` 核对元数据结构。
`images` 按元数据顺序列出，`slot` 是注册表的原始槽位。模块名称必须双向唯一，排序后的序号不能当作镜像号。
`moduleIssues` 记录原始槽位及原因。镜像名匹配成功时，方法表仍可能缺少磁盘数据。

`coverage` 另有两个可选参数。

- `--baseline` 读取同一元数据版本的历史 JSON。两份输入文件的 SHA-256 都匹配时 `sameBuild` 为真，旧报告缺少指纹时为 `null`。计数差值为当前减基线，镜像按唯一名称比较状态。缺少布局统计时 `fieldLayoutDeltas` 为 `null`。请勿将输出重定向到基线文件。
- `--profile` 按[桥的成员清单](../il2cpp-bridge/model-members.json)核对类型直接声明的公开实例字段或零参数 getter。按组查看 `members` 中的缺失、重名或不可读项。此项只核对声明，无法证明运行时行为。

`fieldOffsets` 统计能否读取原始偏移。`fieldLayout` 分实例、静态、线程静态和常量，按字段宽度和对应存储区检查范围。状态区分已核实、无需存储、信息不足和确认越界。`type` 的 `fields[].layout` 和 `dump` 的字段 `binding.layout` 保留逐项结论，解析错误也会随对应绑定导出。

2026-12-16 对[这组 Windows x64 文件](../../docs/research/airl-bridge.md)按 SHA-256 核对后离线复查，元数据版本 29。
95 个镜像全部匹配，52,271 个类型、384,209 个字段、329,662 个返回值和 288,244 个参数解析成功。
334,619 个字段通过范围核对，43,111 个为常量，5,468 个缺少开放泛型布局，1,011 个缺少泛型值类型尺寸。未发现确定越界的字段。

309,048 个方法有可用本地地址。空槽按[方法标志](https://learn.microsoft.com/en-us/dotnet/api/system.reflection.methodattributes)、[实现标志](https://learn.microsoft.com/en-us/dotnet/api/system.reflection.methodimplattributes)及泛型声明归类，包含抽象方法 8,045 个、运行时实现 298 个、泛型方法 2,464 个、泛型类型的方法 9,804 个，另有 1 个原因不明（`no_native_body`）。
`enum2int.dll` 还有 2 项方法表缺少磁盘数据（`method_table_not_file_backed`）。上述缺少地址的项均保留 `rva: null` 和 `unavailable` 原因。这些数字仅适用于该构建。

## 性能

2026-12-16 在同一台 Windows 机器上，用上述 v29 文件对比提交 `25a2ad9f` 和本次优化的开发构建。两版均用 `cargo build -p il2cpp-metadata --offline` 构建，预热后交替运行两个可执行文件。下表为 `--json` 输出的进程耗时中位数，包含读取输入和写出结果，不含编译或事后比对。`coverage` 使用[桥的成员清单](../il2cpp-bridge/model-members.json)，各测 3 次，其余各测 5 次。

| 命令 | 优化前（ms） | 优化后（ms） | 加速倍数 |
|---|---:|---:|---:|
| `info` | 122.9 | 70.2 | 1.75× |
| `type Torappu.PlayerData --dll` | 326.1 | 281.7 | 1.16× |
| `find-fields --contains PlayerData --dll` | 437.4 | 305.7 | 1.43× |
| `find-returns --contains PlayerData --dll` | 382.2 | 270.9 | 1.41× |
| `find-fields --contains i --offset 420 --limit 5 --dll` | 465.5 | 289.5 | 1.61× |
| `coverage --profile … --dll` | 6646.5 | 468.0 | 14.20× |
| `dump --dll` | 1587.6 | 1370.7 | 1.16× |
| `dump` | 520.6 | 453.2 | 1.15× |

上述命令的标准输出和两份完整导出文件在新旧版本间哈希一致。耗时受文件缓存、磁盘和机器负载影响。发布构建未参与本次对照。

- `Metadata` 首次按全名精确查询时才建立全名索引。批量筛选按类型下标缓存匹配结果，统计所有命中，只保留当前页。
- `RuntimeView` 按类型下标缓存解析结果。导出直接借用类型名，按顺序写出字段、方法和参数，无需为每个方法收集参数数组。
- `coverage` 并行计算输入文件指纹和覆盖率。工作区开发构建为共享依赖 `sha2` 启用 `opt-level = 3`，发布构建配置不变。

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
- 字段偏移：注册表的 `fieldOffsets` 是按类型索引的偏移数组指针表，第 i 个类型的
  第 j 个字段偏移 = `fieldOffsets[i][j]`。实例字段实测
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
且至少一半的名称可与元数据镜像唯一匹配。编译器生成的 `__Generated` 等镜像名无需文件扩展名。

模块结构（x64）：`moduleName@0`、`methodPointerCount@8`、`methodPointers@16`、
`adjustorThunks@24/32`、`invokerIndices@40`、`rgctxRanges@64/72`、`rgctxs@80/88`、
`debuggerMetadata@96`、`moduleInitializer@104`、`staticConstructorTypeIndices@112`、
`metadataRegistration@120`、`codeRegistration@128`（本客户端后两项为 0，按可选处理）。

每个类型按声明镜像关联模块。方法 token 必须属于 MethodDef 表，低 24 位是从 1 开始的行号。方法表无法读取、方法标记无效、指针为空和目标地址无效分别记录。

## 结构不变量（`Metadata::validate`）

加载时检查前两项，`info` 和 `coverage` 另行报告后两项。

1. 每个区段长度必须能整除其记录大小，且整段落在文件内；
2. 每个类型的 `field_start/count`、`method_start/count` 区间必须落在对应数组内；
3. 所有类型的字段/方法计数总和必须等于 `fields`/`methods` 区段记录数；
4. 类型 token 的高字节必须是 `0x02`（TypeDef 表），低 24 位是**在所属镜像内**
   的元数据行号，范围 `1..=image.type_count` 且在同一镜像内不重复。

注意第 4 条：token 行号**不等于**它在 `typeDefinitions` 数组里的顺序。设备上
实测有约 8,000 处 token 逆序（HybridCLR/hotfix 与混淆的产物），所以不能用
`type_start + index` 反推 token，也不能反过来用 token 排序当数组下标。

## 适用范围

二进制绑定按当前 PC 客户端 x64 布局解析，只使用文件中实际存在的数据。名称和命名空间保留原值。
热更新后的行为和进程运行时状态须单独验证。其他版本的元数据不在支持范围内。
