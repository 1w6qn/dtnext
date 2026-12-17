# Torappu.AIRL 战斗控制函数还原

2026-12-13，Windows x64。以本机配套文件的 SHA-256 标识构建，未核实市场版本号。

- GameAssembly.dll 为 `814b3bc4344cc46df5d1e0b5817acb41510f46d22e611c509688e9829e660c81`。
- global-metadata.dat 为 `b441c2bcee7b8fd309894239156ebff019d36cf76180901f45a8a231e99b0084`。

使用仓库的 [il2cpp-metadata](../../tools/il2cpp/metadata/README.md) 对照类型、字段布局和方法 RVA，离线检查 x64 分支、调用参数及元数据字符串。下文是语义伪代码，省略运行时初始化、写屏障和枚举器清理。除特别标出的分派外，均描述没有热修复覆盖的路径。未启动客户端，未验证场景、委托绑定或战斗结果。

## 逐帧推进

最重要的断点在公开入口。RVA `5bddf0` 只有委托分派，槽为空时直接返回。私有方法的实现保留在 DLL 里，但这个入口不会自动调用它。旧版 2.7.71 Cpp2IL 标出的 `Conditional("TORAPPU_AIRL")` 与这种现象相符，无法据此确定原始调用代码或热修复如何转换 object。

```csharp
void ManualFrameTick(object frame) {
    hotfix_ManualFrameTick?.Invoke(this, frame);
}

void ManualFrameTickImp(List<FakeNetMessageOpt> frame) {
    if (hotfix_ManualFrameTickImp != null) {
        hotfix_ManualFrameTickImp.Invoke(this, frame);
        return;
    }
    if (frame == null) return;

    var data = new BattleController.FrameData();
    foreach (var op in frame) {
        if ((uint)op.actionType > 2u) continue;
        var sig = new Signiture { uniqueId = op.uniqueId, charId = op.charId };
        var pos = new GridPosition(op.row, op.col);
        var side = (PlayerSide)0;
        switch (op.actionType) {
            case 0: data.AppendSpawn(sig, op.direction, pos, side); break;
            case 1: data.AppendWithdraw(sig, pos, side); break;
            case 2: data.AppendSkill(sig, pos, side); break;
        }
    }
    controller?.ManualFrameTick(data, additionalFrame: false);
}
```

`controller` 表示末尾读取的控制器引用。空列表或全部未知动作仍会在控制器存在时提交一次空操作帧。null 列表直接返回。动作按列表顺序入队，无排序或去重。调用一次能否推进固定帧取决于控制器状态。

| 本构建 RVA | 分支依据 |
| --- | --- |
| `5bda20`、`5bdad0` | 私有入口，优先委托，随后检查列表引用 |
| `5bdb98–5bdbac` | 依次检查 0、减一后为 0、减一后为 1，其余跳回枚举 |
| `5bdd0e → 6d1ad0` | 0 部署，唯一传 direction 的分支 |
| `5bdc93 → 6d1bb0` | 1 撤退 |
| `5bdc20 → 6d19f0` | 2 技能 |
| `533de0`、`5bdd9c → 65f710` | 坐标构造参数为 row、col，循环结束后调用控制器，R8D 为零 |

## 重开

`RestartGame`（`5be550`）的普通路径如下。旧版反编译把 runeJson 误写成 squadJson 的现象不能套用到本构建。这里 RSI 先保存 R9 的 squadJson，随后在 `5be622` 重新从栈载入 runeJson，写入实例偏移 0x68，并作为第二次压缩的输入。

```csharp
void RestartGame(string levelId, string levelJson, string squadJson,
                 string runeJson, int gameModeType) {
    this.levelJson = levelJson;
    this.squadJson = squadJson;
    this.runeJson = runeJson;
    levelCompressed = AutoBattleConvertUtil.CompressString(levelJson);
    runeCompressed = AutoBattleConvertUtil.CompressString(runeJson);

    var input = default(BattleInOut.InParams);
    input.battleId = "AIRLBattle";
    input.stageInfo.levelId = levelId;
    input.gameTagMeta.gameTag = "default";
    input.gameModeMeta = new GameModeMeta {
        modeType = (GameModeType)(byte)gameModeType,
        isDeterministic = true,
        allowManualTick = true,
        playerSide = (PlayerSide)0
    };
    BattleInOut.instance.SetInParams(input);
    GameFlowController.StartScene("airl_battle_loader");
}
```

模式只取低八位，`5be763` 连续写两个值为 1 的布尔字段。末尾 `5be92e`、`5be93c` 依次提交参数和请求切场景，未检查 StartScene 的返回值。此处没有完成关卡加载。历史提交 `a7d2460e` 的独立输入研究记录了 loader 所需的 LevelData、AdvancedCharacterInst[]、PackedRuneInput，录像 Journal.squad 不能直接代替编队。该提交的场景缺失结论仅适用于当时检查的 2.7.91 和 V079 资源。

## 采样与帧计数

```csharp
object GetGameDataSample() => LuaAIRLSampleMgr.instance.SampleGameData();

string SampleGameData() {
    if (!isCallbackReady) return null;
    return m_luaCallback.ExportSampleGameData();
}

uint GetGameFixFrameCount() => BattleController.fixedFrameCnt;
```

`5bd6c6` 尾调用 `2fdab70`。默认就绪条件为回调非空，未就绪在 `2fdabfa` 返回零指针，就绪则调用接口槽 0。返回字符串的内容由 Lua 回调决定，未见可据以还原观测字段的 Lua 实现。帧计数在 `5bd757` 跳到 `6791a0`，读取战斗控制器的固定帧计数。

## 结算与日志

```csharp
void OnGameOver(GameResult result) {
    if (!inited) return;
    AIRLFakerManager.instance.OnGameOver((int)result);
    var journal = controller?.AchieveBattleJournal();
    if (!journal.HasValue) return;
    var log = AutoBattleConvertUtil.CreateBattleLog(journal.Value, null);
    logCompressed = AutoBattleConvertUtil.CompressBattleLog(log);
    gameResult = journal.Value.metadata.gameResult;
}

string GetLog() {
    try {
        return JsonConvert.SerializeObject(new AIRLBattleLog {
            result = gameResult.ToString(),
            battleLog = logCompressed,
            level = levelCompressed,
            rune = runeCompressed
        });
    } catch (/* 捕获类型未核实 */) {
        // 记录错误，省略异常格式化
        return null;
    }
}
```

`5be03a` 将入参交给 Faker，`5be066` 取 Journal，`5be136` 在缺少 Journal 时退出，不覆盖已有日志和结果。`5be1a5`、`5be1ee` 创建并压缩战报。`5be25d–5be298` 从 Journal 起始偏移 4 读取结果，来源与传给 Faker 的入参不同。

`GetLog`（`5bd770`）在 `5bd982` 装箱的类型索引为 92943，对应 AIRLBattleLog，随后调用 JsonConvert.SerializeObject。四个字段均为字符串。错误处理路径在 `5bd9ed` 返回 null。这里没有编队字段，也没有生成训练奖励。
