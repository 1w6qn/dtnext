# 官方数据表与内容包

本文说明当前提取、索引与查询入口。逐表字段、旧版本数量和格式调研见[原清单归档](../archive/common-docs-2026-11-17/data/01-tables.md)。

## 维护入口

- `tools/data-package/src/main.rs`：CLI、官方资源提取与包生成。
- `tools/data-package/src/indexer.rs`：schema 驱动的索引构建。
- `crates/dtnext-data/src/`：运行期包、记录、schema 与索引读取。
- 实际包的 `manifest.json`、`schema.json` 与 `index/`：本版本可用的表和字段。

## 构建与索引

从仓库根目录调用；将占位路径换成实际输入。命令按任务执行，已有内容包可直接复用。

```powershell
. ./scripts/env.ps1
cargo run -p data-package -- build --input "<dat目录>" --hot-update "<hot_update_list.json>" --output data
cargo run -p data-package -- index --package "data/pkg/<content_hash>" --schemas "<schema目录>"
```

`build` 按热更清单 CID 选择白名单表的资源，提取 TextAsset 载荷并识别 FBO 或 AES-JSON。`index` 为可识别的 FBO 表生成索引与 schema 元数据；缺 schema 或不支持索引的表可能跳过。

```text
data/pkg/<content_hash>/
  manifest.json
  tables/<table>.fbo 或 <table>.json
  schema.json
  index/<table>.<container>.idx
```

`schema.json` 与索引由索引步骤补充，不应仅凭目录存在就推断字段查询可用。工具会报告缺表，`build` 并非缺表即失败；需要判断某项能力时，看它实际依赖的表与索引。

卫戍协议共享与赛季结构可从匹配版本的 C# 类型声明补全 `activity_table` schema，再运行上述索引命令。脚本保留其他机制已有的 schema，覆盖 AutoChess 可达类型、嵌套版本字典和相关枚举。

```powershell
pwsh -NoProfile -File scripts/autochess-schema.ps1 -Reference "<客户端类型声明.cs>"
```

## 运行期查询

`Package::open` 打开内容包，FBO 和索引使用 mmap，JSON 表保留自身读取路径。常用接口为 `record`、`record_list`、`root_record`、`keys`、`enum_name`。

- 表、容器和字段名从本包 schema 或记录结构取得，不按旧 JSON 导出形状猜测。
- 缺 schema 的旧包可能以空 schema 打开，不能据此声称结构化字段查询成功。
- `keys` 的调用方在顺序影响状态或随机结果时显式排序。
- 游戏数值优先由规则读取内容包；解析层处理格式，规则层处理业务。

## 按需操作

`list` 用于单包 TextAsset 定位，`scan` 用于目录清点，`verify --package` 核对已登记文件、哈希、载荷与索引。缺表报告与已登记文件通过是两件事，按当前问题解释结果。完整参数用 `cargo run -p data-package -- --help` 查看。

资源发布链的 `current.json → releases/<id>/release.json` 与内容包目录不同，发布和启动导入见[资源更新](../resource-updates.md)。
