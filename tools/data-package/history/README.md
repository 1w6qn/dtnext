# 明日方舟国服资源历史

在仓库根目录用 Python 3.9+ 运行以下脚本，只需 Python 标准库。构建 Git 历史索引还需要支持 `--no-lazy-fetch` 的 Git。两个脚本可独立运行，无需构建 Rust 工具。

## 构建和查询 Git 历史索引

数据源：[Kengxxiao/ArknightsGameData](https://github.com/Kengxxiao/ArknightsGameData)。本索引使用 Git 已提交的路径与对象 ID，不下载或分发游戏内容，也不替代 DoctorateNext 的正式资源发布清单。

- “完整”指镜像时上游公开分支和标签可达提交里，`zh_CN/` 下曾出现的全部文件路径；保留删除和重加。非国服资源路径（如 README 和工作流）保留在 Git 原始表里，不进入资源视图。
- `releases` 中的版本原样取自提交标题；同一个数据版本可能对应多次提交。查到多条时用完整 SHA，不能把提交日期当官方上线时间。
- 每条路径变更相对该提交的第一父提交记录，合并提交和被合并的分支提交各自可查。重命名按旧路径删除、新路径新增记录，不猜测资源身份。
- 既往 Git 没有收录的文件、真正的官方客户端 CDN 清单与 AssetBundle 名称、下载链接、大小或校验值，不能由这些 Git 对象 ID 反推。

```powershell
$mirror = 'data/resource-cache/ArknightsGameData.git'
$index = 'data/resource-cache/Arknights-Resource-History.sqlite'
git clone --mirror --filter=blob:none https://github.com/Kengxxiao/ArknightsGameData.git $mirror
python tools/data-package/history/resource_history.py build $mirror $index
python tools/data-package/history/resource_history.py snapshot $index HEAD --prefix zh_CN/gamedata/excel/
python tools/data-package/history/resource_history.py snapshot $index 6f63c14e27b847ef74b53b00fe51fc322b3cd7ff --prefix zh_CN/gamedata/levels/
```

生成器拒绝浅克隆。默认 `HEAD` 是当前/历史状态的比较基线，可用 `build --head <ref>` 固定基线。更新时先执行 `git -C $mirror remote update --prune`，再运行上述 `build` 命令。检验通过后原子替换目标数据库。

- `resources`：路径和当前/仅历史状态；当前条目附 Git 对象 ID、模式及最后修改提交。
- `resource_history`：路径的新增、修改、删除、类型变化，以及变更前后的对象 ID、模式、提交和数据版本。
- `releases`：带版本标记的提交。父提交关系、引用和索引基线见 `commits`、`parents`、`refs`、`meta`。

```sql
SELECT path FROM resources WHERE presence = 'historical' ORDER BY path;
SELECT sha, status, old_oid, oid FROM resource_history
WHERE path = 'zh_CN/gamedata/excel/activity_table.json';
SELECT sha, committed_at FROM releases WHERE data_version = '26-11-06-12-56-09-07186384';
```

## 登记国服 CDN 清单

准备同一平台、同一版本的原始版本响应和热更清单，将示例中的文件路径换成本地路径。`--platform` 可选 `Windows`、`Android` 或 `IOS`。

```powershell
python tools/data-package/history/register_cdn_snapshot.py --root data/resource-cache/resource-history --platform Windows --version-file "<version.json>" --manifest "<hot_update_list.json>"
```

脚本校验版本信息后，将原始清单保存到 `<root>/<平台>/CN/<resVersion>/hot_update_list.json`，在 `<root>/<平台>/index.csv` 登记客户端版本、清单版本、大小与 SHA-256。已有清单内容或版本元数据冲突时拒绝覆盖。示例使用[历史资源服务](../../../docs/client-service-2026-11-16.md)的默认归档目录。
