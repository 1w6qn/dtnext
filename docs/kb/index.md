# PRTS 机制知识库

> 数据来源：[PRTS Wiki](https://prts.wiki/)，按 [CC BY-NC-SA 4.0](https://creativecommons.org/licenses/by-nc-sa/4.0/) 使用并署名。页面由社区维护，本快照固定到抓取时的修订号；机制结论仍需与官方内容包、当期公告及游戏内实测交叉核对。

> 同步时间：2026-11-18T11:40:21Z · 页面数：40 · 检查更新：`python tools/prts-kb/prts_kb.py status`

## 用法

```powershell
python tools/prts-kb/prts_kb.py sync                 # 增量抓取清单中的页面
python tools/prts-kb/prts_kb.py status               # 比对远端修订
python tools/prts-kb/prts_kb.py list                 # 查看本地收录
python tools/prts-kb/prts_kb.py show 作战机制 --section 2.8
python tools/prts-kb/prts_kb.py search 仇恨 --context 1
python tools/prts-kb/prts_kb.py index                # 重新生成本页
```

页面清单与主题在 [tools/prts-kb/pages.json](../../tools/prts-kb/pages.json)；原始快照（wikitext + 渲染文本）保存在 [data/prts/pages/](../../data/prts/pages/)。

## 主题

| 主题 | 页面 | 说明 |
| --- | ---: | --- |
| [战斗与数值](#combat) | 15/15 | 伤害、属性、攻速、位移、索敌、仇恨等核心公式与判定。 |
| [养成与资源](#progression) | 11/11 | 等级、信赖、模组、招募、基建与商店的规则入口。 |
| [关卡入口](#content) | 3/3 | 关卡分类与常态事务入口；敌人与道具的数值以内容包为准。 |
| [玩法与活动](#modes) | 11/11 | 常驻与限时玩法的规则页；具体活动数值以内容包和当期公告为准。 |

<a id="combat"></a>

## 战斗与数值

> 伤害、属性、攻速、位移、索敌、仇恨等核心公式与判定。

| 页面 | 修订 | 更新时间 | 章节 | 本地文件 |
| --- | ---: | --- | ---: | --- |
| [作战机制](https://prts.wiki/w/%E4%BD%9C%E6%88%98%E6%9C%BA%E5%88%B6?oldid=441625) | r441625 | 2026-10-17 | 50 | [13230_作战机制.json](../../data/prts/pages/13230_作战机制.json) |
| [游戏数据基础](https://prts.wiki/w/%E6%B8%B8%E6%88%8F%E6%95%B0%E6%8D%AE%E5%9F%BA%E7%A1%80?oldid=447894) | r447894 | 2026-11-03 | 103 | [1319_游戏数据基础.json](../../data/prts/pages/1319_游戏数据基础.json) |
| [游戏数据基础/属性计算例子](https://prts.wiki/w/%E6%B8%B8%E6%88%8F%E6%95%B0%E6%8D%AE%E5%9F%BA%E7%A1%80/%E5%B1%9E%E6%80%A7%E8%AE%A1%E7%AE%97%E4%BE%8B%E5%AD%90?oldid=431214) | r431214 | 2026-10-01 | 0 | [13294_游戏数据基础-属性计算例子.json](../../data/prts/pages/13294_游戏数据基础-属性计算例子.json) |
| [数值范围](https://prts.wiki/w/%E6%95%B0%E5%80%BC%E8%8C%83%E5%9B%B4?oldid=444062) | r444062 | 2026-10-28 | 3 | [13286_数值范围.json](../../data/prts/pages/13286_数值范围.json) |
| [伤害分类](https://prts.wiki/w/%E4%BC%A4%E5%AE%B3%E5%88%86%E7%B1%BB?oldid=450401) | r450401 | 2026-11-13 | 3 | [58051_伤害分类.json](../../data/prts/pages/58051_伤害分类.json) |
| [伤判效果](https://prts.wiki/w/%E4%BC%A4%E5%88%A4%E6%95%88%E6%9E%9C?oldid=441587) | r441587 | 2026-10-17 | 2 | [47399_伤判效果.json](../../data/prts/pages/47399_伤判效果.json) |
| [元素](https://prts.wiki/w/%E5%85%83%E7%B4%A0?oldid=450215) | r450215 | 2026-11-11 | 5 | [29138_元素.json](../../data/prts/pages/29138_元素.json) |
| [异常效果](https://prts.wiki/w/%E5%BC%82%E5%B8%B8%E6%95%88%E6%9E%9C?oldid=450388) | r450388 | 2026-11-13 | 20 | [18936_异常效果.json](../../data/prts/pages/18936_异常效果.json) |
| [可抵抗状态](https://prts.wiki/w/%E5%8F%AF%E6%8A%B5%E6%8A%97%E7%8A%B6%E6%80%81?oldid=450341) | r450341 | 2026-11-13 | 4 | [41290_可抵抗状态.json](../../data/prts/pages/41290_可抵抗状态.json) |
| [仇恨](https://prts.wiki/w/%E4%BB%87%E6%81%A8?oldid=449242) | r449242 | 2026-11-09 | 86 | [32314_仇恨.json](../../data/prts/pages/32314_仇恨.json) |
| [索敌的概念](https://prts.wiki/w/%E7%B4%A2%E6%95%8C%E7%9A%84%E6%A6%82%E5%BF%B5?oldid=376233) | r376233 | 2025-11-28 | 0 | [70777_索敌的概念.json](../../data/prts/pages/70777_索敌的概念.json) |
| [选择器](https://prts.wiki/w/%E9%80%89%E6%8B%A9%E5%99%A8?oldid=448187) | r448187 | 2026-11-05 | 15 | [80392_选择器.json](../../data/prts/pages/80392_选择器.json) |
| [生命值](https://prts.wiki/w/%E7%94%9F%E5%91%BD%E5%80%BC?oldid=425018) | r425018 | 2026-09-07 | 4 | [82249_生命值.json](../../data/prts/pages/82249_生命值.json) |
| [部署费用](https://prts.wiki/w/%E9%83%A8%E7%BD%B2%E8%B4%B9%E7%94%A8?oldid=434779) | r434779 | 2026-10-05 | 9 | [85792_部署费用.json](../../data/prts/pages/85792_部署费用.json) |
| [召唤物一览](https://prts.wiki/w/%E5%8F%AC%E5%94%A4%E7%89%A9%E4%B8%80%E8%A7%88?oldid=89933) | r89933 | 2020-06-10 | 0 | [15295_召唤物一览.json](../../data/prts/pages/15295_召唤物一览.json) |

<a id="progression"></a>

## 养成与资源

> 等级、信赖、模组、招募、基建与商店的规则入口。

| 页面 | 修订 | 更新时间 | 章节 | 本地文件 |
| --- | ---: | --- | ---: | --- |
| [信赖值](https://prts.wiki/w/%E4%BF%A1%E8%B5%96%E5%80%BC?oldid=430483) | r430483 | 2026-10-01 | 2 | [1321_信赖值.json](../../data/prts/pages/1321_信赖值.json) |
| [干员模组一览](https://prts.wiki/w/%E5%B9%B2%E5%91%98%E6%A8%A1%E7%BB%84%E4%B8%80%E8%A7%88?oldid=405579) | r405579 | 2026-06-23 | 0 | [33168_干员模组一览.json](../../data/prts/pages/33168_干员模组一览.json) |
| [公开招募](https://prts.wiki/w/%E5%85%AC%E5%BC%80%E6%8B%9B%E5%8B%9F?oldid=430506) | r430506 | 2026-10-01 | 7 | [16213_公开招募.json](../../data/prts/pages/16213_公开招募.json) |
| [罗德岛基建](https://prts.wiki/w/%E7%BD%97%E5%BE%B7%E5%B2%9B%E5%9F%BA%E5%BB%BA?oldid=440697) | r440697 | 2026-10-11 | 12 | [1679_罗德岛基建.json](../../data/prts/pages/1679_罗德岛基建.json) |
| [采购中心](https://prts.wiki/w/%E9%87%87%E8%B4%AD%E4%B8%AD%E5%BF%83?oldid=434045) | r434045 | 2026-10-04 | 21 | [11068_采购中心.json](../../data/prts/pages/11068_采购中心.json) |
| [寻访规则](https://prts.wiki/w/%E5%AF%BB%E8%AE%BF%E8%A7%84%E5%88%99?oldid=430685) | r430685 | 2026-10-01 | 23 | [52144_寻访规则.json](../../data/prts/pages/52144_寻访规则.json) |
| [理智](https://prts.wiki/w/%E7%90%86%E6%99%BA?oldid=410557) | r410557 | 2026-07-26 | 3 | [1324_理智.json](../../data/prts/pages/1324_理智.json) |
| [至纯源石](https://prts.wiki/w/%E8%87%B3%E7%BA%AF%E6%BA%90%E7%9F%B3?oldid=404889) | r404889 | 2026-06-22 | 3 | [1326_至纯源石.json](../../data/prts/pages/1326_至纯源石.json) |
| [合成玉](https://prts.wiki/w/%E5%90%88%E6%88%90%E7%8E%89?oldid=404890) | r404890 | 2026-06-22 | 2 | [1327_合成玉.json](../../data/prts/pages/1327_合成玉.json) |
| [龙门币](https://prts.wiki/w/%E9%BE%99%E9%97%A8%E5%B8%81?oldid=404892) | r404892 | 2026-06-22 | 3 | [1325_龙门币.json](../../data/prts/pages/1325_龙门币.json) |
| [信用](https://prts.wiki/w/%E4%BF%A1%E7%94%A8?oldid=410558) | r410558 | 2026-07-26 | 5 | [1323_信用.json](../../data/prts/pages/1323_信用.json) |

<a id="content"></a>

## 关卡入口

> 关卡分类与常态事务入口；敌人与道具的数值以内容包为准。

| 页面 | 修订 | 更新时间 | 章节 | 本地文件 |
| --- | ---: | --- | ---: | --- |
| [关卡一览](https://prts.wiki/w/%E5%85%B3%E5%8D%A1%E4%B8%80%E8%A7%88?oldid=443900) | r443900 | 2026-10-27 | 19 | [2325_关卡一览.json](../../data/prts/pages/2325_关卡一览.json) |
| [关卡一览/常态事务](https://prts.wiki/w/%E5%85%B3%E5%8D%A1%E4%B8%80%E8%A7%88/%E5%B8%B8%E6%80%81%E4%BA%8B%E5%8A%A1?oldid=443546) | r443546 | 2026-10-26 | 2 | [28509_关卡一览-常态事务.json](../../data/prts/pages/28509_关卡一览-常态事务.json) |
| [关卡一览/资源收集](https://prts.wiki/w/%E5%85%B3%E5%8D%A1%E4%B8%80%E8%A7%88/%E8%B5%84%E6%BA%90%E6%94%B6%E9%9B%86?oldid=430527) | r430527 | 2026-10-01 | 2 | [28508_关卡一览-资源收集.json](../../data/prts/pages/28508_关卡一览-资源收集.json) |

<a id="modes"></a>

## 玩法与活动

> 常驻与限时玩法的规则页；具体活动数值以内容包和当期公告为准。

| 页面 | 修订 | 更新时间 | 章节 | 本地文件 |
| --- | ---: | --- | ---: | --- |
| [活动一览](https://prts.wiki/w/%E6%B4%BB%E5%8A%A8%E4%B8%80%E8%A7%88?oldid=403840) | r403840 | 2026-06-16 | 8 | [1266_活动一览.json](../../data/prts/pages/1266_活动一览.json) |
| [危机合约](https://prts.wiki/w/%E5%8D%B1%E6%9C%BA%E5%90%88%E7%BA%A6?oldid=448688) | r448688 | 2026-11-08 | 9 | [13706_危机合约.json](../../data/prts/pages/13706_危机合约.json) |
| [危机合约/2019](https://prts.wiki/w/%E5%8D%B1%E6%9C%BA%E5%90%88%E7%BA%A6/2019?oldid=402125) | r402125 | 2026-06-11 | 3 | [10064_危机合约-2019.json](../../data/prts/pages/10064_危机合约-2019.json) |
| [集成战略](https://prts.wiki/w/%E9%9B%86%E6%88%90%E6%88%98%E7%95%A5?oldid=448680) | r448680 | 2026-11-08 | 19 | [20416_集成战略.json](../../data/prts/pages/20416_集成战略.json) |
| [保全派驻](https://prts.wiki/w/%E4%BF%9D%E5%85%A8%E6%B4%BE%E9%A9%BB?oldid=434086) | r434086 | 2026-10-04 | 24 | [41642_保全派驻.json](../../data/prts/pages/41642_保全派驻.json) |
| [生息演算](https://prts.wiki/w/%E7%94%9F%E6%81%AF%E6%BC%94%E7%AE%97?oldid=431253) | r431253 | 2026-10-01 | 23 | [49253_生息演算.json](../../data/prts/pages/49253_生息演算.json) |
| [引航者试炼](https://prts.wiki/w/%E5%BC%95%E8%88%AA%E8%80%85%E8%AF%95%E7%82%BC?oldid=444337) | r444337 | 2026-10-29 | 5 | [48311_引航者试炼.json](../../data/prts/pages/48311_引航者试炼.json) |
| [罗德岛防御协议](https://prts.wiki/w/%E7%BD%97%E5%BE%B7%E5%B2%9B%E9%98%B2%E5%BE%A1%E5%8D%8F%E8%AE%AE?oldid=431346) | r431346 | 2026-10-01 | 3 | [26929_罗德岛防御协议.json](../../data/prts/pages/26929_罗德岛防御协议.json) |
| [促融共竞](https://prts.wiki/w/%E4%BF%83%E8%9E%8D%E5%85%B1%E7%AB%9E?oldid=449007) | r449007 | 2026-11-08 | 9 | [68046_促融共竞.json](../../data/prts/pages/68046_促融共竞.json) |
| [卫戍协议](https://prts.wiki/w/%E5%8D%AB%E6%88%8D%E5%8D%8F%E8%AE%AE?oldid=450836) | r450836 | 2026-11-18 | 11 | [85136_卫戍协议.json](../../data/prts/pages/85136_卫戍协议.json) |
| [沉沦者的黑流树海](https://prts.wiki/w/%E6%B2%89%E6%B2%A6%E8%80%85%E7%9A%84%E9%BB%91%E6%B5%81%E6%A0%91%E6%B5%B7?oldid=450683) | r450683 | 2026-11-16 | 20 | [94004_沉沦者的黑流树海.json](../../data/prts/pages/94004_沉沦者的黑流树海.json) |

## 维护约定

- 本页由 `prts_kb.py index` 生成，不要手工编辑；改主题或页面清单请改 `pages.json` 后重新 `sync`。
- 快照用于离线检索规则与公式；引用结论时同时给出页面标题与修订号，便于回溯。
- 活动、关卡与商店数值变化快，以内容包和当期公告为准，PRTS 仅作机制与历史依据。
- 只抓取公开页面，不绕过登录、权限或验证码；请求间隔默认 1 秒。
