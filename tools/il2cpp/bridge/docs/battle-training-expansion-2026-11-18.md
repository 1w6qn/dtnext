# 战斗训练扩展（自动技能与数值倍率）

日期：2026-11-18。对应客户端反编译快照 2.7.71；既有真机基准见
[战斗训练与重复编队](battle-training-2026-11-14.md)。

## 训练设置

设置入口见[原生工具箱](overlay-ux-2026-11-18.md)。

| 设置 | 默认 | 行为 |
| --- | --- | --- |
| 自动释放技能 | 关 | 每 6 个战斗帧调用一次本地干员的 `Character.TriggerAutoSkill()` |
| 干员无敌（训练） | 关 | 把本地干员 `MAX_HP` 原始值放大 1000 倍，并把当前生命补到原生最大值 |
| 干员攻击力 | 100% | 按原始 `ATK` 的 100%～1000% 缩放，步进 50% |
| 干员攻击速度 | 100% | 按原始 `BASE_ATTACK_TIME` 反向缩放；200% 表示攻击间隔减半 |

这些选项与既有训练开关共用 `battle-training` 配置分组，持久化到
`dtnext-plugins.json`；默认全部关闭。

## 实现方式

### 自动技能

只对 `T:allies()` 收集到的本地存活角色调用 `TriggerAutoSkill()`。
该原生方法内部检查 `BasicSkill.IsAutoSkillTriggerable`，因此不会绕过 SP、
技能状态、眩晕或技能自身条件。插件每 6 帧轮询一次，避免每个单位每帧调用；
返回 `true` 时计入 `counts.autoSkill`，失败写入插件错误。

### 无敌

`Entity.attributes:OverwriteRawData(AttributeType.MAX_HP, raw * 1000, true)`，
随后 `SetHpDirectly(maxHp)`。它提高的是生命上限，不是伤害免疫：
固定伤害、百分比伤害、强制退场等机制仍按原生规则执行。

### 攻击力/攻速

- 攻击力：`OverwriteRawData(AttributeType.ATK, originalAtk * percent / 100, true)`。
- 攻速：`OverwriteRawData(AttributeType.BASE_ATTACK_TIME, original * 100 / percent, true)`。

两项都按首次应用时读取的原始值计算，不叠加多次。修改后立即用
`GetRawValue` 回读校验；客户端不接受写入时报告“原生属性未接受修改”。

## 生命周期与还原

- 每个单位、每个属性单独记账 `{before, applied}`；同一属性只记录首次原始值。
- 关闭选项、切换场景、战斗结束或训练总开关停用时，逐项还原。
- 只有当前原始值仍等于本插件写入值时还原，避免覆盖技能/天赋等其他来源的后续修改。
- 单位死亡或离开战斗后丢弃记录，不再触碰其对象。
- 属性表缺失、攻击间隔为 0 或枚举不可用时，插件状态显示具体原因，不静默跳过。

## 已验证与未验证

- 代码路径基于 2.7.71 反编译类型：`Torappu.AttributeType`、`Attributes.GetRawValue`、
  `Attributes.OverwriteRawData`、`Entity.maxHp/hp/SetHpDirectly`、`Character.TriggerAutoSkill`。
- 本轮未启动真实客户端。既有真机证据只覆盖此前的训练项与 2.7.91 运行环境；
  自动技能的实际释放频率、无敌对特殊伤害的效果、倍率与技能期临时属性的叠加，
  都需要在实际战斗中验收。
- 不替换 `Update`，不安装全类 getter hook，不修改共享的敌人/友方 getter。
