# 通用逻辑抽取记录（2026-11-17）

本轮在现有未提交改动基础上重构 `dtnext-rules`，局部修改 18 个已有 Rust 文件，新增两个 crate 内部模块。未变更依赖、端点定义、WAL 操作码或玩家状态结构。

## 抽取结果

| 归属 | 通用能力 | 接入范围 |
| --- | --- | --- |
| [`random.rs`](../../crates/dtnext-rules/src/random.rs) | `next_u64`、`next_f64`、单次 `splitmix64` 混合 | 凭证、寻访、招募、肉鸽地图、保全派驻、加工站、支付、线索、贸易站，共 9 个模块 |
| [`calendar.rs`](../../crates/dtnext-rules/src/calendar.rs) | epoch 日序号转公历年月日 | 信用商店、普通商店、支付，共 3 个模块 |
| [`grant.rs`](../../crates/dtnext-rules/src/grant.rs) | 物品类型枚举转换、`RewardBundle::from_record/from_list` | 战斗、签到、开服奖励、剧情回顾、训练场，共 11 个直接调用点 |

新增接口均为 `pub(crate)`，未扩大对外公共接口。奖励组移除 10 个重复私有函数，净减少 51 行；奖励定义解析集中在现有发奖模块，没有增加独立的通用工具 crate。

## 行为保持与边界

- 随机原语保留原常量、wrapping 运算、高 53 位浮点换算。各业务继续自行处理种子、取模或浮点抽样，以及空池、单元素池是否消耗随机数。公开招募使用完整 `u64 / u64::MAX` 的加权换算保持原样；支付生成字符串时的种子反馈方式也保留。
- `VoucherRng`、加工站 `SeededRng` 及 `WorkshopRng` 的现有接口不变。凭证与加工站的 FNV 种子组装方式不变。
- 日历函数保留信用商店和普通商店原有算式；支付仅原先使用了等价的 `day` 局部变量。业务日界、月份编号和 UTC 字符串格式仍由各模块决定。
- 保全派驻的本地日期函数使用 `div_euclid`，在极端整数输入下与其他实现的溢出路径不同，本轮保留。
- 奖励解析保留空 ID、数量缺省 0、类型未知时回退 `MATERIAL` 的行为；列表维持原顺序并跳过非表项，业务过滤仍在调用方进行。
- `campaign.rs` 内的历史实现、`story_review` 内联历史模块及所有 `**/legacy.rs` 均未修改，保留旧 WAL 的规则解释。

## 验证结果

| 验证 | 结果 |
| --- | --- |
| 五份原始 SplitMix64 状态推进函数与公共实现静态比对 | 通过；规范化字段引用及数字分隔符后，函数体一致 |
| `cargo build -p dtnext-bin -p dtnext-bench`（先加载 `scripts/env.ps1`） | 通过，覆盖规则、分片、网络、服务端及基准程序 |
| `pwsh -NoProfile -File scripts/contract.ps1 -Check` | 通过；340 endpoints、348 service codes、333 covered、348 type mappings |
| `git diff --check -- crates/dtnext-rules/src` | 通过；仅有 Git 换行配置提示 |
| 新模块 `rustfmt --check` | 工具不可用：本地 `stable-x86_64-pc-windows-gnu` 未安装 `rustfmt` |

按项目约定未新增自动化测试。本轮未部署或重启服务，未执行真实客户端或 WAL 重放验证；静态等价检查与构建不代替这些运行时验证。

本轮源码快照、分组差异和构建日志保存在 `tmp/common-functions-2026-11-17/`；其中 `build.log`、`contract-check.log` 记录实际命令结果，`rewards.diff` 记录奖励组局部差异。`current.patch` 仅覆盖已保存快照的文件及新增模块，不包含日期组修改的两个商店调用方，也不表示整个工作树相对 HEAD 的差异。
