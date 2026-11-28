# economy 族审计（shop 34 + templateShop 2 + pay 6 + gacha 12 + charRotation 4 + depot 8 = 66 条）

> 范围：已实现路由的 econ 语义对齐。审计方法/判据/纪律见 [README.md](README.md)；
> 只读审计，未改任何代码/契约/数据。内容包探针 \`crates/dtnext-data/examples/tmp_economy_probe.rs\` 用完已删。

## 摘要

- 2026-11-17 `/shop` 续核：34 条路由的计价、限购、实例扣减、明确失败和新旧 WAL 已完成本轮验证，详见 [商店闭环报告](shop-2026-11-17.md)。下方逐行判定保留历史阶段；尤其 `useVoucherSkin` 把 `currencyUnit` 当券 ID、末档复购及空成功等问题，以续报为准。支付、盲盒和缺少可信 live-ops 数据的边界没有据此变成可售。

- 结论：**OK 37 / WEAK 28 / DEV 0 / BUG 0 / MISSING 1**（合计 66；第一百七十切片把支付订单迁入玩家所属分片状态库 aux（`pay:orders`，`aux_set_durable`，旧 `data/pay/orders.json` 仅一次性导入）⇒ `/pay/getUnconfirmedOrderIdList` 的「全局文件无锁、跨分片可能丢单」风险消除、WEAK→OK ⇒ OK 36→37、WEAK 29→28；第一百六十四切片把 High/Classic/Low/EPGS/Rep 五条列表端点换成 2026-11-12 官服真实响应载荷并透传窗口/分组/progressGoodList（DEV→WEAK，缺的只是随 live-ops 刷新数据）、`/shop/getSocialGoodList` 对照官服抓包后由 OK 降 WEAK（日命名/形状一致，但商品池与累计信用仍是夹具推导）⇒ DEV 5→0、WEAK 23→29、OK 37→36；第一百六十一切片实现 `/shop/getGPGoodList` 官方载荷数据化（MISSING→OK，36 件礼包 + 组/商品窗口 + 等级门 + 目录校验 + 月卡禁售），第一百六十切片实现 `/gacha/tenAdvancedGacha` 限定十连券（DEV→OK）、第一百六十轮把 `/templateShop/buyGood` 复核为 WEAK（营业窗口/分组解锁/限购/PROGRESS 均已在位，仅夹具数值不可信）⇒ OK 35→36、WEAK 22→23、DEV 7→5；第一百五十九切片复核 B3（`doubleCount` 首充口径 + `/pay/confirmOrder` 共用发货）、第一百六十轮复核 B2（`/templateShop/getGoodList` 已只读）后把三条过期 BUG 行改判 OK；第一百零三/一百零四切片修 D1/D2、第一百三十九切片修 D6、第一百四十切片修 D4/D5、第一百四十一切片修 D3、第一百五十切片修 B1 的 LS/HS/CLASSIC/ES 四区、第一百五十二切片按官服存档修正 B1 的首同步误清与重置范围后按表逐行重算）。
- 2026-11-17 寻访续核：共享保底、SINGLE／ATTAIN／联动保证、真实券实例、动态提示及原生网络／模型验收已完成，详见 [续报](gacha-2026-11-17.md)。旧历史缺失、缺专属详情和未证路径按报告明确处理；下方 TOP 10 保留历史问题及其阶段说明，不代表这些寻访问题仍然存在。

TOP 10 需要修的问题（按严重度）：
1. ~~\`/shop/buyLowGood\` 等 7 个 buy 端点：限购/购买记录永不重置~~（**第一百五十切片已修 LS/HS/CLASSIC/ES 四区**：按 PRTS 原文做惰性月度轮转，见细节 B1；REP 与 ES 信物批次官方无固定周期、内容包无批次表，保持不重置并记 WEAK）。
2. \`/templateShop/getGoodList\`：**读端点凭空补币并写档**。\`template_shop.rs:97-101\` 当 \`coin < total\` 直接把商店币抬到"购全店总额"并落档 → 免费货币漏洞。
3. ~~\`/pay/confirmOrder\` + \`/shop/buyCashGood\`：**首充倍率口径错**。~~（**第一百五十九切片已修**，见 B3）\`shop_buy.rs:636-644\` 首次购买按 \`diamondNum*2+plusNum\` 发，忽略 \`doubleCount\` 字段数值；
   夹具中 CS_1 \`diamondNum=1,doubleCount=3\`（少发 1）、CS_6 \`diamondNum=99999,doubleCount=99999\`（若可售则**超发 99999 源石**）。
4. \`/gacha/getFreeChar\`：**井参数硬编码 300**（**第一百四十切片复核为陈旧结论：早已数据化，现判 OK**），不读内容包 \`LimitParam{hasFreeChar,freeCount,limitedCharId}\`；目标取详情 UP 列表第一个而非 \`limitedCharId\`；
   老限定池 \`freeCount=0\` 也会发井 → 多送限定六星。
5. \`/gacha/advancedGacha\`（联动/ATTAIN 池）：**联动池 120 井与 attain6Count 整块未实现**（**第一百四十切片已修主语义**：老式/循环式 120 井 + ATTAIN 计数，next5/must6Level 待证）。
   内容包 \`LinkageParam.guaranteeTarget6Count=120\`、\`LinkageRuleId=LINKAGE_R6_01\`，存档 \`gacha.linkage[poolId][ruleId].{next5,next5Char,must6,must6Char,must6Count,must6Level}\` 与 \`gacha.attain[poolId].attain6Count\` 全仓 0 引用。
6. \`/shop/getLMTGSGoodList\` + \`buyLMTGSGood\`：**限定商店用 2021 年静态夹具**（5 条 \`LIMITED_23_0_1_*\`，价 \`LMTGS_COIN_2301\`），
   内容包 \`shop_client_table.LimitedShopSchedule\`（27 条，按池给 \`LMTGSId/StartTime/EndTime\`）0 引用 → 当前期限定商店/币种对不上。
7. \`/shop/getSocialGoodList\` + \`buySocialGood\`：**信用商店不每日轮换**，固定下发 2021-11-06 的 10 件（goodId 前缀 \`SOCIAL20211106_\`）。
8. \`/shop/getGPGoodList\`：**礼包目录缺失**。内容包 \`ShopGPDataDict\` 880 条 / \`ShopUnlockDict\` 880 条 / \`TabDisplayData\` 183 条 0 引用，
   静态夹具只有 weekly 4 + monthly 4 + oneTime 4，\`monthlySub/levelGP/chooseGroup\` 均为 0 → 月卡/等级礼包/自选礼包不可售。
9. \`/gacha/tenAdvancedGacha\`：**限定十连券不识别**。\`gacha_table.LimitTenGachaItem\` 26 条（\`LIMITED_TKT_GACHA_10_1401\` + EndTime）未读，
   \`resolve_cost\` 固定扣 \`TKT_GACHA_10\`（\`gacha.rs:872\`），请求 itemId 被忽略 → 限定券永远用不掉、普通券可顶替。
10. \`/gacha/buyRecruitSlot\`：**招募位不受办公室等级约束**，\`recruit.rs:548-569\` 只要 \`slotId<=existing+1\` 就建槽；官方招募位上限由基建办公室等级决定（prts 公开招募）。

## 逐路由表

判定依据列：内容包/官方数据优先；\`未验证\` 表示只有参考实现/推断。

### gacha（12）

2026-11-17 当前实现、原生网络／玩家模型及恢复复核见 [gacha 续报](gacha-2026-11-17.md)，前轮 HTTP 与契约细节见 [2026-11-16 专题](gacha-2026-11-16.md)。下表反映当前代码，不沿用历史行号。
| 路由 | 权威依据 | 我们的实现（文件:行） | 判定 | 说明与建议 |
| --- | --- | --- | --- | --- |
| /gacha/advancedGacha | 官方池／详情原文、原生类型与真实实例样本 | gacha.rs；gacha_guarantee.rs；分片 op182 v3 | OK | 标准／中坚分组共享、独立池隔离及有来源迁移；SINGLE／ATTAIN／联动保证已核验；94单券按真实实例扣减，原生网络／模型通过；未知旧史边界见续报 |
| /gacha/tenAdvancedGacha | 原始 FBO、官方详情、GachaType／ConsumableInfo | gacha.rs；分片 op183 v3 | OK | 与单抽共用共享保底及保证；组合余额与扣减共用有效实例计划；定向／限定自动选券、分摊及失败回滚实测，v1／v2恢复兼容 |
| /gacha/getPoolDetail | 原生 GetDetailGachaResponse／6★提示文案；官方详情 | gacha.rs；分片 pool_has_rate_up | OK | hasRateUp按实际软保底概率计算，49／50及原生提示值已核对；0..4组枚举，缺本池详情明确失败，不借池 |
| /gacha/choosePoolUp | 原始 DynMeta.rarityPickCharDict／SpecialGachaPercentDict | gacha.rs | OK | 候选、档位、人数、重复和一次确认校验；FESCLASSIC/SPECIAL/BACKFLOW 按官方权重，合法确认后实际寻访通过 |
| /gacha/getFreeChar | 原始 LimitParam；RewardItemModel；官方商店档期 | gacha.rs；分片 op185 v3 | OK | 目标与门槛数据化；CHAR＋charGet及原生领取标志通过；附加币数字实例／精确期限修复，旧版本恢复不变；附加1币业务仍属继承语义，证据边界见续报 |
| /gacha/normalGacha | 官方 RecruitPool/RecruitConstants；原生配置类 | recruit.rs；分片 op113 v2 | OK | 空闲槽、1–9h/10min 档、标签归属/最多3个/去重、余额前置；专用扣减许可；specialTagId 非 0/-1 明确拒绝 |
| /gacha/finishNormalGacha | 官方 RecruitRarityTable/SpecialTagRarityTable；GachaResult | recruit.rs；分片 op115 v2 | OK | 时间与状态校验、抽卡结果/划词/新词写 WAL；修复随机兜底越过官方稀有度上限；旧概率细则保留报告边界 |
| /gacha/cancelNormalGacha | 原生 slotId；招募状态机 | recruit.rs；分片 op111 v2 | OK | 必填槽号，仅运行中且未自然到期可取消；不返许可，不可空槽免费刷新 |
| /gacha/syncNormalGacha | 原生空对象请求；玩家招募时钟 | recruit.rs；分片 op110 v2 | OK | 严格对象体；到期 2→3，重复同步不重复发奖 |
| /gacha/boostNormalGacha | 原生 buy/slotId；7002 类型 | recruit.rs；分片 op114 v2 | OK | 专用扣加急许可；缺票失败不改状态，自然完成不重复扣费；非零 buy 未证而明确拒绝 |
| /gacha/buyRecruitSlot | 官方槽位解锁文本／办公室等级 | recruit.rs；分片 op112 v2 | OK | 连续槽/上限/解锁门槛；已有空闲槽幂等，禁止覆盖运行/待领取槽 |
| /gacha/refreshTags | 原生 RefreshTagsGachaRequest/Response；办公室状态 | recruit.rs；分片 op116 v2 | OK | 只刷新空闲槽；真实正实例进驻及人脉余额；刷新结果/余额记录 WAL，回放不重新随机 |

### shop（34）
| 路由 | 权威依据 | 我们的实现（文件:行） | 判定 | 说明与建议 |
| --- | --- | --- | --- | --- |
| /shop/buyCashGood | 夹具 data/shop/CashGoodList.json（6 条） | shop_buy.rs:606-651 | OK | 第一百五十九切片复核：首充按 `doubleCount`、非首充 `diamondNum+plusNum`，按商品各一次；默认 free_cash=false 属产品 fail-closed（细节 B3） |
| /shop/buyClassicGood | 官服：通用凭证区中坚凭证每月 1 日 4:00 清除购买记录 | shop_buy.rs:380-605,477-525 | WEAK | 第一百五十切片：`progressInfo` 按月清；`info`（招聘合同）官方随常驻中坚池轮换、无数据源不清（详 B1） |
| /shop/buyEPGSGood | 活动商店现金币；EPGS（寻访参数模型）无限库存 | shop_buy.rs:380-605 | OK | 第一百五十切片复核：EPGS 商品 `avail=-1` 无限库存，本就不需要轮转（旧 BUG 判定前提有误）；静态 48 条 |
| /shop/buyExtraGood | 官服：活动时间窗 + ES 模组数据块每月月初重置 4 次 | shop_buy.rs:380-605,428-451,534-538 | WEAK | 第一百四十一切片按原始窗口拒绝过期；第一百五十切片顺带按月清 `ES_xShdShopMonth*` 条目；ES 信物批次无数据源不重置 |
| /shop/buyFurniGood | 夹具 294 件（家具币/源石） | shop_buy.rs:680-722 | OK | 先校验限购/余额后扣费发货 |
| /shop/buyFurniGroup | 参考实现：组购买全成或全败 | shop_buy.rs:724-786 | OK | 组内逐件校验，失败零副作用（优于参考实现） |
| /shop/buyGPGood | 内容包 ShopGPDataDict 880 / ShopUnlockDict 880 | shop_buy.rs:842-870 | WEAK | 默认拒绝（无支付回调）；启用 free_cash 时按静态 12 礼包发，礼包目录不全（M2） |
| /shop/buyGPGoodWithTicket | 券面价==礼包价（参考实现） | shop_buy.rs:872-918 | WEAK | 校验思路正确，但礼包来源仍是静态夹具 |
| /shop/buyGachaSkinGood | 参考实现缺失；内容包无盲盒商品 | shop_buy.rs:837-840 | MISSING | 无盲盒池数据 → 一律拒绝（当前数据下无副作用，但语义整块缺失） |
| /shop/buyHighGood | 官服：高级凭证区寻访/中坚凭证、加急许可、模组数据块每月 1 日 4:00 刷新 | shop_buy.rs:380-605,477-525 | WEAK | 第一百五十切片按月清 `info`+`progressInfo`；合同/信物/T4 官方随常驻池轮换、本轮按月近似（R2） |
| /shop/buyLMTGSGood | 内容包 LimitedShopSchedule 27 条 | shop_buy.rs:380-620；limited_shop.rs | OK | 第一百零四切片已改为当期池商品/代币（自动生成 + 静态当期前缀合并），购买与列表同源（D2 已修） |
| /shop/buyLowGood | prts：资质凭证区每月 1 日 4:00 清空购买记录并重置库存 | shop_buy.rs:380-605,477-525 | OK | 第一百五十切片：`shop.LS.info` 月度惰性清空（基线反推 + 幂等 + 重放一致，详 B1） |
| /shop/buyRepGood | 官服：采购凭证区按活动批次补货 | shop_buy.rs:380-605 | WEAK | 批次不定期且内容包无批次表 → 不做轮转（无证据，不发明语义）；当前静态表买后不可补 |
| /shop/buySkinGood | 夹具 159 皮肤；价格 18（源石） | shop_buy.rs:788-836 | WEAK | 价格/折扣来自夹具未核；已拥有检查在实现内（参考实现无） |
| /shop/buySocialGood | 官方信用商店每日刷新 | shop_buy.rs:380-479,510-544 | OK | 第一百零三切片：按日期种子生成当日商品 + 每日重置 + 合同总量按信物数（D1 已修） |
| /shop/checkForbidden | PC 2.7.91 PlayerSyncParam / PlayerCheckForbiddenResult | shard::shop_check_forbidden | OK | 全局和本账号限制取并集；购买与抽取入口同步校验 |
| /shop/decomposeClassicPotentialItem | 参考实现 troop.ts | shop_buy.rs:921-1000 | OK | 按潜能道具全部库存转凭证，不扣货币 |
| /shop/decomposePotentialItem | 参考实现 troop.ts | shop_buy.rs:921-980 | OK | 同上 |
| /shop/getCashGoodList | 夹具 6 条（含测试礼包 CS_6_r1 diamondNum=99999） | shop.rs:247-251 | WEAK | 正常；但 CS_6 测试商品应剔除或不可售 |
| /shop/getCashGoodPurchaseResult | PC 2.7.91 ShopCashGoodPurchase DTO（精确路由绑定未实测） | shard::pay | OK | 读取落盘的尚未展示收据；不发奖、不回填首充历史 |
| /shop/getClassicGoodList | 官方响应载荷 data/shop/ClassicGoodList.json | shop.rs:193-212 | WEAK | 第一百六十四切片：官方抓包 38 件（34 无期限 + 1 当前 + 3 未来）、progressGoodList 49 组、newFlag，透传语义同 High。残留：同 High（需随 live-ops 刷新） |
| /shop/getEPGSGoodList | 官方响应载荷 data/shop/EPGSGoodList.json | shop.rs:228-233 | WEAK | 第一百六十四切片：官方 54 件（`startTime`+`sortId`，`availCount=-1` 为无限库存，无 `newFlag`），购买按窗口与库存校验、-1 可复购。残留：活动开闭无独立数据源，靠 `startTime` 近似 |
| /shop/getExtraGoodList | 活动时间窗 | shop.rs:242-254,435-460 | WEAK | 第一百四十一切片：按商品自身窗口过滤（不再顺移 now+90 天）；活动开关仍未校验 |
| /shop/getFurniGoodList | 夹具 294 件/15 组 | shop.rs:258-264 | WEAK | 形状补全正确，数值未核 |
| /shop/getGPGoodList | 官方响应载荷 data/shop/GPGoodList.json + 内容包 ShopGPDataDict 880/TabDisplayData 183 | shop.rs:293-440 | OK | 第一百六十一切片：36 件礼包按官方 2026-11-08 抓包（周/月组窗口、oneTime 窗口、levelGP 等级门、monthlySub 月卡）、goodId 目录校验（月卡由根字段 `ShopMonthlySubGoodId` 例外）、租期轮转写 WAL op213；自选/条件组官方恒空，非缺陷。月卡只下发不售卖（需支付回调写订阅账本） |
| /shop/getGoodPurchaseState | CS 契约 + 参考实现 | shop.rs:280-300 | OK | 按请求桶名判 1/-1，未知桶忽略 |
| /shop/getHighGoodList | 官方响应载荷 data/shop/HighGoodList.json | shop.rs:221-241,435-460 | WEAK | 第一百六十四切片：整体换成 2026-11-12 官服抓包（54 件 = 34 无期限 + 17 当前窗口 + 3 未来窗口、progressGoodList 143 组、newFlag ["ES"]），列表完整透传（客户端自按 `goodStartTime/goodEndTime` 过滤，含未来窗口），购买侧仍按窗口拒绝。残留：新批次需随 live-ops 刷新数据文件 |
| /shop/getLMTGSGoodList | LimitedShopSchedule 27 条 | shop.rs:244-252；limited_shop.rs | OK | 第一百零四切片：按当期 LIMITED 池生成 7 件商品（UP 六星/五星 + 历史限定六星），静态表只留当期池前缀（D2 已修） |
| /shop/getLowGoodList | 官方响应载荷 data/shop/LowGoodList.json | shop.rs:183-192 | WEAK | 第一百六十四切片：官方 37 件 3 组（`lggThreshold` 0/1490/11990、`shopEndTime`、`type`、`newFlag` 透传）+ `refresh_ls_shop` 期次轮转（写 `shop.LS` 四字段、WAL `OP_SHOP_REFRESH_MONTHLY {"ls":true}`、重放幂等、过期不轮转）。残留：delta 只带变化叶子（官服恒带完整 `shop.LS` 对象，按叶子合并等价） |
| /shop/getRepGoodList | 官方响应载荷 data/shop/RepGoodList.json | shop.rs:234-240 | WEAK | 第一百六十四切片：官方 24 件（`startTime`+`sortId`+`availCount` 如 860、`newFlag`），透传下发。残留：库存刷新周期无独立数据源 |
| /shop/getSkinGoodList | skin_table.CharSkins 存在性 | shop.rs:241-246 | WEAK | 过滤不存在皮肤+slotId 重排（好）；数值夹具 |
| /shop/getSocialGoodList | 官方信用商店每日刷新 | shop.rs:265-270 | WEAK | 第一百零三切片实现 7 行候选池按当日种子抽 10 件（D1 已修）；第一百六十四切片对照 2026-11-12 官服抓包（`SOCIAL20261112`，10 件、`charPurchase`/`costSocialPoint` 11106/`creditGroup` creditGroup2）：日命名与条目数、字段形状一致，但商品池仅 1 件重合、累计信用 113520 vs 11106 ⇒ 池与累计仍由夹具推导，需 live-ops 数据 |
| /shop/getVoucherSkinGoodList | 夹具无 isRedeem 商品 | shop.rs:271-275,425-439 | WEAK | 恒空列表（数据缺失，非逻辑错） |
| /shop/useVoucherSkin | 参考实现 R3 免费兑换漏洞 | shop_buy.rs:1000-1015 | WEAK | 要求 isRedeem + 凭证足额 + 未拥有（未移植漏洞）；夹具无商品 → 恒拒绝 |

### templateShop（2）
| 路由 | 权威依据 | 我们的实现（文件:行） | 判定 | 说明与建议 |
| --- | --- | --- | --- | --- |
| /templateShop/getGoodList | 内容包 activity_table.basicInfo.templateShopId（本族未用） | template_shop.rs:82-125 | OK | 已改为只读（不补币、不改档，`changed:false`）；`nextSyncTime` 仍为 -1（客户端不消费，见细节 B2） |
| /templateShop/buyGood | 夹具 templateShop.json（自述"数值不可信"） | template_shop.rs:373-487 | WEAK | 第一百六十轮复核：营业窗口（内容包活动时间优先）、分组 `preGroup` 解锁、`availCount` 限购、PROGRESS 档位均已校验/实现；残留只有夹具数值不可信 |

### pay（6）
| 路由 | 权威依据 | 我们的实现（文件:行） | 判定 | 说明与建议 |
| --- | --- | --- | --- | --- |
| /pay/confirmOrder | PC 2.7.91 PayConfirmOrderResponse.Good | shard::pay | OK | 只认本人已付款订单或明确开启的开发订单；发货与收据原子落盘，首充与直购共用账本 |
| /pay/confirmOrderAppstore | 客户端不走 | server.rs:4224-4244,5837 | WEAK | 回固定体（参考实现同） |
| /pay/confirmOrderAppstoreNew | 同上 | server.rs:4224-4244 | WEAK | 回固定体 |
| /pay/createOrder | PC 2.7.91 PayCreateOrderResponse | net::external_pay / shard::pay | OK | 可信前端可接配置的微信或支付宝；不接官服 SDK；开发订单需显式开关 |
| /pay/createOrderAppstore | 客户端不走 | server.rs:5837 | WEAK | 回固定体 |
| /pay/getUnconfirmedOrderIdList | 分片 state.redb aux 行 pay:orders（durable） | pay.rs:183-198,dtnext-shard/src/lib.rs:8928 | OK | 第一百七十切片：订单从全局 JSON load-modify-save 迁入玩家所在分片 aux（单写者、durable、旧文件一次性导入）；kill -9 重放不丢单不双发 |

### charRotation（4）
| 路由 | 权威依据 | 我们的实现（文件:行） | 判定 | 说明与建议 |
| --- | --- | --- | --- | --- |
| /charRotation/createPreset | 原生契约 + gamedata_const 默认配置和上限 + 实机 | char_rotation.rs:create_preset | OK | 2026-11-16 已完成：修复未解析 JSON、无容量上限；默认配置读内容包，不切 current，见 [报告](charRotation-2026-11-16.md) |
| /charRotation/deletePreset | 原生删除按钮／回调保护 + 实机 | char_rotation.rs:delete_preset | OK | 2026-11-16 已完成：禁止删除当前预设，未知／重复删除空 delta |
| /charRotation/setCurrent | 原生字段 + 内容表／拥有记录 + 实机 | char_rotation.rs:set_current | OK | 2026-11-16 已完成：完整预验证后同步显示与动态开关；商业皮肤按 skin_table.CharId 推导干员；重启恢复通过 |
| /charRotation/updatePreset | 原生 UpdateFlag / ExaminResponse / 解锁记录 + 实机 | char_rotation.rs:update_preset | OK | 2026-11-16 已完成：flag 隔离、非当前不污染全局、拥有权与 slots 上限、profileSp/skinSp、UTF16 名称长度和原子性；WAL 保存 flag |

### depot（8）

2026-11-16 已纠正此前“材料关系可作随机池”等判断，详见[本轮实现与验证](depot-2026-11-16.md)。以下是当前状态；随机概率／保底缺官方数据时不开放消耗。

| 路由 | 权威依据 | 我们的实现（文件:行） | 判定 | 说明与建议 |
| --- | --- | --- | --- | --- |
| /depot/getCharGachaVoucherDetail | 原生 CharGachaVoucherData | depot.rs:char_info_json | WEAK | 独立 charGacha 运营配置，缺池回 null；不再冒充自选池 |
| /depot/getMaterialVoucherDetail | 原生 ItemVoucherData + 官服捕获 | depot.rs:material_info_json_with_table | WEAK | 独立 materialGacha 展示配置，历史捕获不含概率 |
| /depot/getVoucherDetail | 原生契约 + 官方 VoucherRelateList | depot.rs:voucher_info/detail_json | OK | plain；奖励真实类型，官方白名单优先，非随机详情 |
| /depot/useCharGachaVoucher | 原生契约 + 显式运营权重 | depot.rs:apply_char_voucher_with_table | WEAK | 已实现 charGet、库存／时效与实际结果 WAL；仅单抽无保底配置，官服概率未证 |
| /depot/useFullPotentialItem | 官方 FullPotentialCharacters/MaxPotentialLevel | depot.rs:use_full_potential | OK | 绑定干员提至真实上限；错误目标／已满不消耗 |
| /depot/useMaterialVoucher | 原生契约 + 显式运营权重 | depot.rs:prepare_material_voucher_with_table | WEAK | 抽样前查库存／上限，记录实际数量；缺权重不扣不发 |
| /depot/useOptionVoucher | 官服批量样本 + 官方关系／包内容 | depot.rs:use_option_voucher_with_items | OK | 聚合校验选择次数，芯片包展开，失败原子 |
| /depot/voucherGacha | 原生请求响应 + 辅助自选池 | depot.rs:voucher_gacha_with_items | OK | 指定干员自选，不是随机抽取；完整 ItemGet/charGet |

## 细节（DEV/BUG/MISSING 的复现与修法）

### 总根源 S1：商店族以"参考夹具"代替内容包（DEV 面）
- 证据：\`crates/dtnext-rules/src/economy/shop.rs:1-11\` 明说列表响应=静态表 \`data/shop/*.json\`；用 \`grep shop_client_table crates/\` 只命中注释，
  **代码 0 引用**。而内容包 \`shop_client_table\`（1.3MB，14 根）有：\`RecommendList\` 1195、\`ShopGPDataDict\` 880、\`ShopUnlockDict\` 880、
  \`LimitedShopSchedule\` 27（\`GachaPoolId/LMTGSId/StartTime/EndTime\`）、\`TabDisplayData\` 183、\`ChooseShopRelations\` 9。
- 影响：礼包目录、礼包解锁条件、限定商店时间窗、推荐位全部靠夹具；夹具还停留在 2021~2023 年数据（见 D1/D2/D3、M2）。
- 修法（按性价比）：先补三类内容包读取——① LimitedShopSchedule（限定商店）② ShopGPDataDict/ShopUnlockDict（礼包目录+解锁）
  ③ TabDisplayData/RecommendList（现金商店展示）；静态表仅保留"价格×库存"这类内容包没有的字段，并在加载期与内容包做交集校验。

### B1（BUG，第一百五十切片已修 LS/HS/CLASSIC/ES 四区，余 REP 降 WEAK）：商店购买记录/限购永不重置
- 官方依据（PRTS 采购中心/凭证交易所原文，2026-11 实读）：
  - 资质凭证区（LS）：「除运营公告的特殊情况外，资质凭证区每月 1 日 4:00 清空一次购买记录，并重置所有物品的库存」；
  - 高级凭证区（HS）：「寻访凭证/十连寻访凭证、中坚寻访凭证/十连中坚寻访凭证、加急许可和模组数据块的刷新时间：每月 1 日 4:00」；其余常驻标准寻访合同、职业信物、T4 材料「随常驻标准寻访池同步更换刷新」；
  - 通用凭证区（CLASSIC）：「中坚寻访凭证/十连中坚寻访凭证每月 1 日 4:00 清除购买记录和刷新库存」；
  - 采购凭证区（ES）：「模组数据块每月月初刷新重置兑换次数为 4 次」，ES 信物「不定期追加和刷新」（无批次表）；
  - 寻访参数模型（EPGS）：无限库存（`avail=-1`）；情报凭证区（REP）：按活动批次补货（无固定周期）。
- 数据源结论：内容包 63 张表无 `shop_table`，`shop_client_table` 14 个容器与 `item_table.ShopRelateInfoList` 只有开售排期/分组，**没有任何「限购周期/重置时刻」字段** ⇒ 无法逐商品数据化，只能按全局规则 + goodId 前缀族（`ES_xShdShopMonth*`）实现。
- 旧实现问题（已修，第一百五十切片）：`shop.rs:1-11` 自述"读端点不写存档，刷新留给写端点/后台任务"，但全仓无任何轮转；且旧 `refresh_monthly_shop` 在存档没有月键时会无条件清 `shop.LS.info` —— 导入真实档首同步就丢 14 条购买历史。
- 首同步误清（第一百五十二切片修正）：官服存档对拍发现 `refresh_monthly_shop` 用 `shop.LS.curShopId` 反推存档月份（`N=(year-2019)*12+month-4`）会把官服档 `lggShdShopnumber90`（2026-10 周期）判成「跨月」⇒ 首同步清掉 `HS.info` 31 条（shop 分区 47 条差异）。调研 [shop-monthly-rotation-notes.md](docs/research/shop-monthly-rotation-notes.md)（官方 2026-11-08 `getLowGoodList` 抓包返回 `number91`、`shopEndTime=2026-12-01 03:59:59+08`；参考实现 `DoctoratePy/server/shop.py:216-320`）证明编号由服务端在列表请求时按当前时间生成、syncData/登录不推进，存档 90 只是「落后一期」。修法：删除反推函数，首见存档一律只记 `dnExt.shop.lsResetMonth` 基线、不清档；轮转从 syncData 移到商店列表端点（Low/High/Classic/Extra）与购买端点。
- 重置范围按官方「商品粒度」（第一百五十二切片）：HS/CLASSIC **不整块清** `info`——官服档 HS.info 31 = 30 条 `count=0` 常驻皮肤结构项（`HS_31xxx`，`goodEndTime=-1`）+ `HS_2086 count=1`；CLASSIC.info 30 条 `KS_6xxx` 皮肤；官方新号模板 `defaultSyncData.json` 就带 HS/CLASSIC 各 29 条 count=0。改为 `reset_scoped_progress`：只把 `progressInfo` 里 key 数字后缀 = 当月商品编号（`12*(year-2019)-5+month`，2026-11=90，官方抓包 `HS_3091.progressGoodId=AAA90`）的条目归零（count=0/order=1），旧月 key 保留；LS 仍清 `info`；ES 仍只清 `ES_xShdShopMonth*`。
- 信用商店日轮（第一百五十二切片）：首见存档按 `shop.SOCIAL.curShopId`（`SOCIALYYYYMMDD`，可信当日锚点）判同日，不再无条件清 `SOCIAL.info`（官服档 3 条当日记录保留）。
- 验证（第一百五十二切片）：官服档首同步 shop 分区逐字节一致（HS.info 31 / SOCIAL.info 3 / progressInfo 保留），全分区 diff 55→4（余 4 条纯时间驱动）；真实档 1.json 导入保留 LS 14 / HS 34 / ES 22 / CLASSIC 8；跨月列表端点清 LS.info、当月 AAA90 归零、旧 key 保留、syncData 只读、首次列表响应 delta 带轮转改动；`tmp/s152/verify.mjs` 40 断言（含列表端点轮转后 SIGKILL 由 WAL op=212 `OP_SHOP_REFRESH_MONTHLY` 重放补回、二次同步幂等）。已知缺口：轮转不推进 `LS.curShopId/curGroupId`（服务端列表体仍来自 `data/shop` 静态夹具，推进编号但不换 goodList 会更不一致；当期商品数据源到位后再补，见 shop-monthly-rotation-notes §4.1）。
- 剩余（记为 WEAK/无数据源，不发明语义）：HS 寻访/加急/模组数据块的 `info.count` 归零缺商品级数据（目前只按 progress key 月份后缀）；CLASSIC 中坚寻访凭证 ladder key 无当月编号规律；HS 合同/信物/T4 随常驻池轮换、ES 信物批次、REP 批次无数据源；`getGoodPurchaseState` 不触发轮转（该端点无 now，正常客户端先 syncData）。

### B2（BUG，**已修**，见下文「B2（已修）」；勿据此再开任务）：/templateShop/getGoodList 补币写档
- 证据：\`template_shop.rs:72\` 注释"商品列表：归一配置 + allPriceDict + nextSyncTime，必要时补足商店币"；
  \`:91-101\` 若商店有 \`price.id\` 且 \`coin < shop_purchase_power(shop)\` 则 \`coin=total; write_coin(...); changed=true\`，\`:114-115\` 落档。
- 复现：任意活动模板商店 \`getGoodList\` 后 \`tshop.<shopId>.coin\` 被抬到"买光全店"总额 —— 读端点发币。
- 修法：删除补币分支；如需展示"买全店需多少币"，放到响应 \`allPriceDict[].maxPrice\`（已实现）即可，不改存档。
  参考实现这么做是为了让客户端不卡余额提示，属"参考实现简化"，不能照抄。

### B3（BUG，**已修**，见下文「B3（已修 + 口径裁决）」；勿据此再开任务）：首充双倍按 ×2 计算，忽略 doubleCount 数值（/shop/buyCashGood、/pay/confirmOrder 发货）
- 证据：\`shop_buy.rs:636-644\`：\`first_purchase && double_count > 0 → diamonds*2+plus\`；\`data/shop/CashGoodList.json\`：
  CS_1 \`{price:6,diamondNum:1,doubleCount:3}\`、CS_2 \`{30,6,12}\`、CS_3 \`{98,20,40}\`、CS_6 \`{520,99999,99999,"给你们的小礼物"}\`。
  → CS_1 少发 1（3 vs 2）；CS_6 若在售则多发 99999；CS_2/3/4/5 恰好 2×所以看不出问题。
- 修法：直接以 \`doubleCount\` 作为首购总量（\`amount = doubleCount\`，不叠加 plusNum；**本文末「2026-11 第二轮」已用 PRTS 源石交易所原文证实「doubleCount 即首充到手总量」**）、\`doubleCount<=0\` 时 \`diamondNum+plus\`，
  并在加载期断言 \`doubleCount ∈ {0, diamondNum*2}\`、剔除"测试礼包"（CS_6 这类 \`diamondNum>1000\` 的条目）。
  参考实现 \`misc.ts:269-274\` 同样只把 doubleCount 当布尔，属参考实现简化，不能作为口径。

- 状态（第一百五十九切片复核）：`56a6612` + `8a39bc8` 已修；独立探针 `tmp/s159/probe.mjs` 118/0（首购 CS_1=3、CS_2=12、CS_3=40，`doubleCount<=0` 回退，异常礼包双入口拒绝，pay/直购共用首购账本，kill -9 不双发）。本节保留为问题描述。

### D1（DEV，第一百零三切片已修）：信用商店不每日轮换
- 证据：\`shop.rs:265-270\` 直接 clone \`SocialGoodList.json\`；文件内 10 条 goodId 前缀 \`SOCIAL20211106_\`（2021-11-06 生成），
  \`credit-shop-rows.json\`（7 行物资池）与 \`creditGroup\` 只作为展示字段合并，无"按日种子抽 10 件"逻辑。
- 官方：信用商店每日 4:00 刷新 10 件（具体刷新时刻与商品池规则待证；参考实现 \`social.ts:92-171\` 动态生成亦可作线索）。
- 修法：按（日期 + uid/全局）种子从 \`credit-shop-rows\` 抽 10 件（含干员合同槽），goodId 用日期派生；把"当日至"写进 \`shop.SOCIAL\` 并惰性刷新；
  list/buy 共用同一派生函数，WAL 只记派生结果。
- 已实现（第一百零三切片）：`credit_shop.rs` 日期种子 RNG（字符串哈希 + 线性同余）、7 行候选池抽 9/10 件、-50%/-75% 主档 + 允许特价物资 -95%/-99%、
  干员合同取 `CreditUnlockGroup` 组序第一个未满 6 信物干员、`dnExt.shop.socialDay` 控制每日重置；64 项断言全绿（42 live + 9 WAL 重启 + 13 次日轮换）。
- 对参考实现的修正：合同价格依据是「累计信用消费」（存档 `costSocialPoint`），参考实现按「已购信物档位」推导会在买入后把价格顶到更高档，
  只在存档缺字段时作兜底；合同总限购也必须按 `charPurchase` 而不是当日 `info`，否则剩余量与当日计数叠加会误拒。

### D2（已修，第一百零四切片）：限定商店（LMTGS）与当前卡池脱节
- 证据：\`data/shop/LMTGSGoodList.json\` 5 条：\`goodId:LIMITED_23_0_1_1\`、\`startTime:1635739200\`、\`price:{id:"LMTGS_COIN_2301",count:300}\`（2021-11）；
  \`shop.rs:222-227\` 纯 clone，无池过滤/时间窗。内容包 \`shop_client_table.LimitedShopSchedule\` 27 条明确 \`LMTGSId/StartTime/EndTime\`（如 LIMITED_14_0_1→LMTGS_COIN_1401），
  \`gacha_table.GachaPoolClient[].LMTGSID\` 也逐池给出币种（\`LIMITED_14_0_1→LMTGS_COIN_1401\`，probe 实测）。
- 修法：加载期用 LimitedShopSchedule + 当前开池列表生成当期 5 件（goodId/商品/币种），按 EndTime 过滤；静态表只作 fallback。

### D3（DEV，**第一百四十一切片已修**）：过期时间窗被顺移 → 历史限时商品常驻在售
- 证据：\`shop.rs:355-373 shift_expired_windows\`：\`end<now → goodStartTime=now-60, goodEndTime=now+90*86400\`；用于 High/Classic/Extra 列表（\`:203,:216\`）。
  注释自述这是参考实现 \`_keepStaticGoodsOpen\`。
- 影响：官服已下架的限时商品（高级凭证区轮换、活动商店旧货）在我们这里永久可买 → 经济/口径偏差。
- 修法：删除顺移；商品数据换成内容包/官方周期数据后按 \`startTime/endTime\` 过滤；缺数据的旧条目直接不下发。
- 修法：删除顺移；商品数据换成内容包/官方周期数据后按 \`startTime/endTime\` 过滤；缺数据的旧条目直接不下发。
### D4（DEV，**第一百四十切片改判：陈旧结论，现为 OK**）：/gacha/getFreeChar 井参数硬编码
- 代价（fail-closed）：内容包 63 张表没有 \`shop_table\`，High/Classic/Extra 没有官方商品清单与周期（\`shop_client_table\` 只有展示/解锁/礼包/GP/LMTGS 档期，\`item_table.ShopRelateInfoList\` 只有 StartTs）⇒ 冻结 1760000000 时高级区与资质凭证区变空（真实档 high 19→0、classic 3→0、extra 17→16、low 28→28）。数值仍来自夹具。
- 验证 \`tmp/s142/probe.mjs\` **66 断言全绿**（Lead 独立 fresh 复跑一致）：过期不下发、窗口内与静态表逐项一致、同天两次逐字节一致、过期直购拒绝、合法购买扣费发货、\`now==end\` 边界、kill -9 持久；high 0.67-0.76/0.90-0.95ms、extra 0.41-0.47/0.56-0.62ms。
### D4（DEV）：/gacha/getFreeChar 井参数硬编码
- 证据：\`gacha.rs:54 LIMIT_FREE_THRESHOLD=300\`；\`:1284\` 仅判 \`rule_type=="LIMITED"\`；\`:1287-1290\` 取 \`up_list(...SIX_STAR).first()\` 作为目标。
  内容包 \`GachaPoolClient[].LimitParam\`（Base64 内嵌）字段名实测为 \`{hasFreeChar, freeCount, limitedCharId, version}\`（如 LIMITED_14_0_1 \`limitedCharId=char_391_rosmon\`），我们 0 引用。
- 影响：① 老限定池 \`freeCount=0/hasFreeChar=false\` 也被按 300 发井；② 目标六星取 UP 列表第一个，\`limitedCharId\` 不同时会发错干员。
- 修法：加载期解码 LimitParam（复用 dtnext-data 的 JObject Base64 + flatbuffers 读取），\`freeCount/hasFreeChar/limitedCharId\` 进 PoolInfo；
  \`claim_free_char\` 用 \`freeCount\` 做阈值、\`limitedCharId\` 做目标、\`hasFreeChar=false\` 直接拒。
### D5 / M1（MISSING，**第一百四十切片已修**）：联动池 120 井、ATTAIN 计数、LinkageRuleId 账本整块缺失

### D5 / M1（MISSING）：联动池 120 井、ATTAIN 计数、LinkageRuleId 账本整块缺失
- 证据：内容包 \`LINKAGE_17_0_1.LinkageRuleId=LINKAGE_R6_01\`、\`LinkageParam.guaranteeTarget6Count=120\`（probe 实测）；
  存档 \`gacha.linkage[poolId][ruleId] = {next5,next5Char,must6,must6Char,must6Count,must6Level}\`（5 池）、\`gacha.attain[poolId]={attain6Count}\`（4 池）。
  代码侧 \`grep must6|next5|attain gacha.rs\` 只命中 \`rule_container\` 的 \`"ATTAIN"=>"attain"\`（不读写字段）。
- 影响：联动池 120 抽必得联动六星、next5 五★保障、ATTAIN 池的 attain6Count 进度全部不生效；客户端可能显示/期待这些账本。
- 修法：PoolInfo 加 \`linkage_rule/guarantee_target6_count\`；抽卡时按规则推进 \`gacha.linkage[pool][rule]\`（含 must6/must6Char 命中即发）与 \`gacha.attain[pool].attain6Count\`；
  \`getPoolDetail\` 下发对应字段。先做 120 井（must6/must6Count/must6Char），next5 与 must6Level 待证后再补。

- **修复（第一百四十切片）**：\`gacha.rs\` 新增 \`LinkageWell\` 与 \`linkage_well\`/\`linkage_read\`/\`linkage_force_target\`/\`finish_linkage\`/\`advance_attain_count\`；\`pull_one\` 先算 \`ordinal=pity.cnt+1\`，到 120 抽强制目标 6★（老式 \`guaranteeTarget6Count\` 命中收尾、新式 \`loopTarget6Count\` 命中后 \`count\` 重置），抽后推进 \`gacha.linkage\`/\`gacha.attain\` 账本；旧档 \`must6Count = 120 - gacha.normal[pool].cnt\` 逐池吻合。\`getPoolDetail\` 透传井参数（缺文案兜底）。shard/net/契约零改动（recorded 回放复用同一账本函数）。
- 验证 \`tmp/s140/probe.mjs\` **116 断言全绿**：真实档 gacha 全量零差异、119 不强制/120 强制 \`char_456_ash\`、循环井重置、ATTAIN 上限、\`getFreeChar\` 门槛、kill -9 不翻倍；getPoolDetail 0.52/0.60ms、advancedGacha 0.56/0.71ms。**仍缺**：\`next5/next5Char/must6Level\` 只保留字段不推进（无证据）；ATTAIN 不强制定名单干员。
### D6（DEV，**第一百三十九切片已修**）：/gacha/buyRecruitSlot 不受办公室等级约束
- 证据：\`recruit.rs:548-569\` 只校验 \`0<=slotId<=existing\`，缺失槽位按空槽补建，不查 \`building\` 办公室等级、不扣任何资源。
- 官方：prts「公开招募」——"升级基建办公室，可将招募位上限最多扩展至 4 个"；联络次数上限 3、12h 恢复 1 次。
- 修法：从 \`building.rooms\`（MEETING/HIRE 房间等级）或内容包 \`building_data\` 取办公室等级→招募位上限；\`slotId>=上限\` → 400。
- **修复（第一百三十九切片）**：内容包 `gamedata_const.normalRecruitLockedString = ["通关0-2后解锁","通关0-2后解锁","人力办公室2级后解锁","人力办公室3级后解锁"]` 恰好 4 条、与 4 个招募位一一对应 ⇒ 上限 4、前两槽靠通关 0-2 解锁、后两槽靠办公室等级 2/3，且**不收费**（原判「不扣费」不是缺陷，是官服行为）。实现：`recruit.rs` 加 `MAX_RECRUIT_SLOTS=4` / `RECRUIT_UNLOCK_STAGE="main_00-02"` / `RECRUIT_SLOT_HIRE_LEVEL=[2,3]`；`slot_id>=4` → 400，`0/1` 要求 `dungeon.stages[main_00-02].state>=2`，`2/3` 要求 `building.roomSlots[*].roomId=="HIRE"` 的最高 `level>=2/3`（`hire_room_level`）；WAL 重放（`tags` 为 `Some`）跳过校验，避免重放时建筑等级/关卡状态与记录时刻不一致导致重放失败。验证 `tmp/s139/probe.mjs` **78 断言全绿**（真实档四槽全可买 / 0-2 未通关拒 / 无办公室拒后两槽 / 办公室 2·3 级逐级放开 / 乱序与越界拒 / kill -9 重放与快照模式保持 / P50 0.72ms）。

### M2（MISSING）：GP 礼包目录/月卡/等级/自选礼包
- 证据：\`data/shop/GPGoodList.json\` 只有 weeklyGroup 4 / monthlyGroup 4 / oneTimeGP 4，\`monthlySub/levelGP/chooseGroup\` 均 0；
  内容包 \`ShopGPDataDict\` 880（\`GoodId/GiftPackageId/DisplayName/CondTrigPackageType\`）、\`ShopUnlockDict\` 880、\`ChooseShopRelations\` 9 全未用；
  \`pay.rs:8-11\` 自述"GP_ 且无发放项（月卡等）拒绝且订单保留"。
- 影响：月卡、等级礼包、自选礼包、条件触发礼包不可售；\`buyGachaSkinGood\` 同样无盲盒数据（M3，见上表）。
- 修法：读 ShopGPDataDict+ShopUnlockDict 建立礼包目录（含解锁/限购/时间窗），月卡（monthlySub）单独建模（有效期/每日领取），
  自选礼包用 ChooseShopRelations + chooseOptionToGoodDict；价格仍来自 AllProductList/活动配置。

- **【第一百零四切片已修】**：新增 `crates/dtnext-rules/src/economy/limited_shop.rs`——当期池取 `GachaTables::current_limited_pool`（窗口内优先、空档回退最近已开放），
  商品 = 本池 UP 六星 300 契约 + UP 五星 75 契约 + 历史限定六星最多 4 个各 300 契约；`goodId=<poolId>_<序号>`、`availCount=-1`；
  静态 `LMTGSGoodList.json` 只保留当期池前缀、与自动生成按 goodId 去重（自动在前）；列表与购买共用 `limited_list`，购买按 `price.id` 扣对应池契约。
  验证：冻结 1762500000（LIMITED_67 窗口）38 项断言（25 + WAL 4 + 空档回退 LIMITED_64 9）；延迟 0.83/1.88ms、0.87/3.05ms。

## 未验证 / 风险

1. **内容包字段语义**：\`LimitParam\` 的 \`hasFreeChar/freeCount\` 与 \`LinkageParam.guaranteeTarget6Count\` 是 Base64 内嵌 flatbuffers，只确认了字段名与字面值（120、char_391_rosmon 等），
   未逐位解码验证默认值语义（如 freeCount=0 表示"无井"还是"未配置"）→ 修 D4/M1 前建议先写一次性解码探针核对 3~5 个池。
   ——**第一百四十切片已解**：\`LimitParam\` 三字段与 \`LinkageParam.guaranteeTarget6Count/loopTarget6Count/guaranteeTarget6Char\` 均已解码并对拍官服档（\`must6Count=120-cnt\` 逐池吻合），\`freeCount=0\` 表示老池无井（\`hasFreeChar=false\` 同步出现）。
2. **官方周期细节**：资质凭证区每月 1 日 4:00 重置已由 prts 证实；采购凭证区/信用商店的精确刷新时刻与商品池规则本轮未取到 wiki 正文（prts 页面为 JS 分节，载荷不完整），
   标注「待证」。若后续拿到 wiki 段落，D1/B1 的周期键实现需按官方刷新时刻（04:00 UTC+8）对齐。
3. **参考夹具数值**：\`data/shop/*.json\`、\`AllProductList.json\`、\`templateShop.json\` 均自述/推断与参考实现同源、数值不可信；
   本审计只核对形状与明显异常（CS_1 doubleCount=3、CS_6 diamondNum=99999），未逐商品对照官服价格表。
4. **首充语义（已证实）**：PRTS 采购中心「源石交易所」充值表（2026-11 实读）证实 `doubleCount` 是"首购到手总量"（￥6=1+2=3、￥30=6+6=12、￥648=130+130=260），非首充为 `diamondNum+plusNum`；CS_1=3 与官方 ￥6 档吻合，不是异常样本。详见文末「2026-11 第二轮」B3。
5. **pay 并发（已修）**：原 `data/pay/orders.json` 由分片在请求路径 load/modify/save、跨分片共享同一文件无锁；第一百七十切片迁入玩家所属分片 `state.redb` 的 aux 行 `pay:orders`（`aux_set_durable`），单分片单写者、不再有跨进程共享文件，旧文件仅首次启动导入。
6. **charRotation**：4 条路由无内容包/官方数据可对照，判定依据仅为参考实现与 CS 契约（推断），字段同步集合可能与官服有差。
7. **公招 finish 划词**：\`RecruitRarityTable/SpecialTagRarityTable\` 使用方式与官方"划词"算法的等价性未逐例验证（本族只做了 OK/待证标记）。
8. **限定十连券**：\`LimitTenGachaItem\` 26 条含 \`EndTime\`，但客户端 useTkt 与 itemId 的组合方式未在 CS 契约中确认 → D 修复前先用客户端实测一次"限定十连券十连"请求。

## 细节（2026-11 第二轮：economy 剩余项修复）

> 依据：PRTS 采购中心「源石交易所 / 凭证交易所」原文（2026-11 实读）+ 内容包 `activity_table.BasicInfo` + 真实档。
> 探针：`tmp/slice-economy-p0/probe.mjs`（55 断言全绿，端口 18700+）。

### B2（已修）：`/templateShop/getGoodList` 只读 + `buyGood` 营业窗口/分组解锁

- 读端点只返回静态配置 + `allPriceDict`，**不补币、不写档**（参考实现「补足到购全店总额」是私服便利，会造成免费货币漏洞；commit 56a6612 已去掉，本轮回归验证：真实档首同步与连续两次读端点 `tshop` 分区逐字节不变）。
- `buyGood` 补营业窗口：内容包 `activity_table.BasicInfo.<actId>.Value.TemplateShopId`（327 条里 115 条登记，如 `act3mainss → shop_act3mainss`）→ 窗口取 `[StartTime, RewardEndTime]`（商店跟随奖励兑换截止关闭；同商店复刻多期任一覆盖即营业）；内容包没有的 `sandbox_1/2` 回退外置表 `startTime/endTime`（`end=-1` = 无期限）。
- 分组解锁：外置表 `shopGroup.preGroup` + `groupExtraData.lockDesc`「购买完前一阶段解锁新奖励」（实测仅 sandbox_1 的 9 组 / sandbox_2 的 4 组使用）——前一组 NORMAL 商品买满 `availCount` 且 PROGRESS 商品走完全部档位才解锁下一组；组自身 `startTime` 未到同样拒绝。
- 窗口外/未解锁：`{result:1, itemList:[]}` 零副作用。探针覆盖 sandbox_2 未开放、`shop_act16mini` 窗口过期拒绝、`shop_act3mainss` 窗口内成功、sandbox_1 阶段二前置未买完拒绝/买完后可买。

### B3（已修 + 口径裁决）：首充 `doubleCount` = 首充到手总量；异常礼包双入口 fail-closed

- PRTS「源石交易所」充值表实证：￥6 首充 1+2=**3**/非首充 1、￥30 首充 6+6=**12**/非 7、￥98 40/24、￥198 80/50、￥328 132/90、￥648 260/185 ⇒ `amount = doubleCount`（首充）/ `diamondNum + plusNum`（非首充），**不能**写 `doubleCount + plusNum`（audit 初稿建议会把 ￥30 档多给 1 颗，已否）。夹具 `CS_1={1, doubleCount:3, plusNum:0}` 与官方 ￥6 档吻合，不是异常样本。
- 异常礼包（`CS_6 diamondNum=doubleCount=99999`「给你们的小礼物」为测试礼包）：加载期 `sanitize_cash_goods` 从 `getCashGoodList` 剔除 + `buy_cash_good` 购买/发货前复核（`diamondNum∈1..=1000`、`plusNum∈0..=1000`、`doubleCount∈{0, 2×diamondNum}` 或已知特例 `diamondNum==1 && doubleCount==3`），`/shop/buyCashGood` 与 `/pay/confirmOrder` 双入口同源拦截。
- **pay 免支付 fake 模式改配置门控**：`shard::pay_confirm_order` 原硬编码 `fake_mode=true`（默认配置下 `/pay/confirmOrder` 可发 99999 源石），改为 `self.shop_free_cash`——默认 `shop_free_cash=false` 走 real 模式（只认已支付订单），开启时保留私服免支付便利但仍受异常礼包拦截。

### B1/D3（部分已修 + 证据保留）：凭证区月度轮转与 Extra 过期窗口

- PRTS 凭证交易所原文：资质凭证区（LS）「每月 1 日 4:00 清空购买记录并重置所有物品库存」；高级凭证区（HS）「寻访凭证/十连、中坚寻访凭证/十连、加急许可、模组数据块 每月 1 日 4:00 刷新」；通用凭证区（CLASSIC）「中坚寻访凭证/十连 每月 1 日 4:00 清除购买记录和刷新库存」。
- 实现：存档月键惰性轮转（`dnExt.shop.lsResetMonth`，UTC+8 04:00 边界，幂等、WAL 重放按记录时间戳重算一致、节点不存在不建空节点）；本轮补 HS 的 `info`（含模组数据块限购）+ `progressInfo`、CLASSIC 的 `progressInfo`，触发点 syncData + 购买前。
- **D3 已修**：Extra（采购凭证区）列表不再把过期窗口顺移到 `now±90 天`——`shift_expired_windows` 只处理「有限的已过期窗口」（`end>0 && end<now`），`goodEndTime=-1` 视为无期限；购买侧按原始 `goodStartTime/goodEndTime` 拒绝过期/未开始商品（`-1` 可买），WAL 重放同路径。
- 保留（证据不足，不复现）：HS 池内合同/信物/T4 材料官方「随常驻标准寻访池轮换」（本轮按月清 info 近似，已知副作用：同一合同跨月可再买一次）；采购凭证区（ES）/情报凭证区（Rep）官方按批次/复刻活动补货，内容包与外置表无批次清单（静态表为 2019–2021 旧批次）；寻访参数模型（EPGS）无限库存无需轮转。
- 探针：跨月 LS/HS 记录清空 + HS.progressInfo 复位 + 同商品可再买、同月购买记录保留/重启幂等、SIGKILL 重放 shop 分区逐字节一致；Extra 列表窗口与静态表逐条一致、过期商品拒绝零副作用、`-1` 可买。
