# 模组归属与可用形态对齐（2026-11-15）

## 范围

本轮仅修正已实现的 `/charBuild/unlockEquipment`、`/charBuild/upgradeEquipment`、`/charBuild/setEquipment` 共用的目标解析与归属校验，不新增端点，不迁移已有装备状态，不改响应字段，也不扩展省略 `templateId` 时的当前职业回退语义。

规则实现位于 `crates/dtnext-rules/src/account/equip.rs`。形态通关条件复用 `char_ops::template_unlocked`；该函数的 `pub(crate)` 可见性调整由同轮主代理负责。战斗中的模组任务形态隔离由主代理另行处理，不属于本文的验证范围。

## 证据与语义

- 客户端 `Torappu/UniEquipData.cs` 同时声明 `charId` 和 `tmplId`，前者是角色本体，后者区分同一本体的职业；不能用请求 `templateId` 代替本体归属。
- 客户端 `Torappu.UI/UnlockEquipmentRequest.cs`、`UpgradeEquipmentRequest.cs` 带有 `charInstId`、`templateId`、`equipId`；升级另带 `targetLevel`。对应响应类继续沿用现有 `PlayerDeltaResponse` 契约，本轮没有新增返回字段。
- 官方内容包 `7b477ef37290279afe6453925b661b3fb9f882d5934cb8e0e3d204ed2627d793` 中，`uniequip_002_amiya`、`uniequip_002_amiya2`、`uniequip_002_amiya3` 的 `CharId` 都是 `char_002_amiya`，但 `TmplId` 分别为空、`char_1001_amiya2`、`char_1037_amiya3`。空值代表基础职业，比较时归一为角色本体 ID。
- 同包 `char_patch_table.Infos[char_002_amiya].TmplIds` 登记术师、近卫、医疗三形态。`UnlockConds` 要求近卫通过 `main_08-16`，医疗通过 `main_14-20`，要求状态均为 `PASS`。
- 只读导入官方存档 `D:/develop/DoctorateTs/data/user/databases/1.json` 的阿米娅实例为 `1`，其本体 `equip` 为空；基础术师的装备实际在 `tmpl.char_002_amiya`，另外两职业在各自模板中。因此基础形态有现成模板节点时，必须原地修改该节点，不能另造本体装备副本。
- 五份指定参考实现均已检索。`LocalArknights` 的 `charBuild` 与 `processArray`、`OpenBachelorS` 的 `bp_charBuild.py` 支持按已有职业节点操作的语义；`DoctoratePy` 和公开 `opendoctoratepy-ex-public` 的部分路由较简略，后者解锁/升级仍为占位；`openbachelors-roguelike` 没有提供足以增加本轮归属规则的实现证据。未将参考中的缺失校验直接当作官服许可。

## 修复前复现

使用真实内容包调用实际规则函数，保存状态来自官方存档的独立内存副本。涉及高级模组的场景仅在副本中补足任务、成长和材料，排除其他门槛的干扰。每次拒绝校验比较操作前后的整份内部存档 JSON，原始导入文件未被修改。

| 场景 | 请求关键字段 | 修复前观察 |
| --- | --- | --- |
| 跨角色证章 | 阿米娅 `charInstId=1`、`templateId=char_103_angel`、`equipId=uniequip_001_angel` | 解锁成功，凭空创建能天使模板节点，随后装备成功；证章本身无材料和任务要求 |
| 伪造职业 | 阿米娅、`templateId=char_not_a_template`、`equipId=uniequip_002_amiya` | 创建伪模板，解锁扣除 40,000 龙门币，随后装备与升级成功 |
| 阿米娅跨职业 | `templateId=char_1001_amiya2`、`equipId=uniequip_002_amiya3` | 医疗模组写入近卫节点，扣除 40,000 龙门币，随后装备与升级成功 |

根因为旧归属条件接受 `EquipDef.CharId == 请求templateId` 或 `EquipDef.CharId == 实例CharId`，既没有同时绑定本体与形态，也没有读取 `EquipDef.TmplId`；缺失目标节点时还会从本体复制一个模板。

## 修正行为

1. 模组 `CharId` 必须等于角色实例的本体 `charId`。
2. 请求目标职业必须等于模组的归一职业 ID：非空 `TmplId` 原样使用，空值归一为本体 `CharId`。省略或空 `templateId` 仍表示基础职业，不自动采用 `currentTmpl`。
3. 基础职业沿用现有存储位置：有 `tmpl.<baseCharId>` 则使用该节点，否则使用本体；没有状态搬迁。
4. 非基础职业必须登记在该角色的 `char_patch_table.Infos.TmplIds` 中，满足通关解锁条件，而且对应模板对象已经存在。装备路由不创建或初始化模板。
5. 三个现有路由共用同一解析器，在装备写入和材料扣除前完成全部归属与可用性校验。旧存档即便已经含有非法、已解锁的装备槽，也不能据此继续升级或装备。

成长、任务完成度、各级信赖点、逐级材料合并、重复解锁等既有规则保持原算法。

## 修复后核验

临时探针名称为 `equip_ownership_alignment_probe`，通过 `cargo run -p dtnext-rules --example equip_ownership_alignment_probe --offline` 调用真实包与规则函数；核验后已删除源文件，不保留自动化测试。

11 组拒绝场景均得到 `unlock.changed=false`、`set.changed=false`、`upgrade.changed=false`；整份状态 JSON 深比较不变，龙门币及材料未变化，没有新增模板节点：

- 上述跨角色、伪形态、阿米娅跨职业三组原始复现。
- 近卫与医疗各自未通过主线门槛两组。
- 已满足主线但近卫模板节点缺失一组。
- 医疗模组省略 `templateId` 一组，确认没有扩大 `currentTmpl` 回退。
- 预先植入跨角色、伪形态、错误职业的已解锁模组三组。
- 近卫模组已解锁，但对应主线仍未通过一组。

以下五组合法操作均成功完成解锁、升至二级、升至三级及装备，最终 `locked=0`、`level=3`、`currentEquip` 正确。每一项材料及龙门币消耗与真实表逐项汇总相符；重复解锁不会改变状态或再次扣费，阿米娅本体空 `equip` 保持不变。

| 合法场景 | `templateId` | 模组 | 解锁至三级合计龙门币 |
| --- | --- | --- | ---: |
| 普通能天使 | 省略 | `uniequip_002_angel` | 300,000 |
| 阿米娅术师，显式职业 | `char_002_amiya` | `uniequip_002_amiya` | 150,000 |
| 阿米娅术师，省略职业 | 省略 | `uniequip_002_amiya` | 150,000 |
| 阿米娅近卫 | `char_1001_amiya2` | `uniequip_002_amiya2` | 150,000 |
| 阿米娅医疗 | `char_1037_amiya3` | `uniequip_002_amiya3` | 150,000 |

规则编译使用 `cargo check -p dtnext-rules --offline`，局部补丁以 `git diff --check` 检查。HTTP、返回增量和 WAL 重启恢复由主代理进行同轮集成核验；本文不将规则层探针等同于这部分集成结果。
