# Windows 桌面包人工放行记录

用于 #96、#98、#100：双击发行入口、分别在冷机与旧版环境验收，以及五条普通玩家路线。与[发行流程](github-release.md#发行前的验收记录与复现入口)配合使用；CI、夹具、预检、模拟升级都不能代替实测。

## 先做什么

- 只用确认来源及发布者的正式 Windows x64 桌面**完整版**候选 ZIP，记录独立核对后的外层 SHA-256 与项目版本。来源或发布者无法确认就记录失败，不绕过 Windows 警告。
- `cold` 用没有开发工具、没有单独 PowerShell 7 的全新 Windows x64；`upgrade` 用另一独立环境，保留较旧同类型包、旧档和配置副本。验证程序回退与档可读是两件事。其他五条用隔离普通测试档，不用管理员或满配档，不碰玩家日常档。
- 实操按钮一次，再记录预期和实际。`--steps 路线` 输出固定预期；如断网或故意触发安全可逆的异常，实际发生且后续含义符合预期才写 `ok`。意料外失败即使手动恢复也写 `recovered`、保留原记录，再从入口复验。只完成了一部分就记录前缀，不补想象的步骤。

## 记录格式

UTF-8 JSON。下例仅是未完成的模拟，不能作放行证据。每次独立尝试加一条到 `attempts`。

```json
{
  "schema": 1,
  "attempts": [{
    "id": "cold-a", "case": "cold", "input": "ordinary-fixture",
    "session": "clean-a", "environment": "clean-win-x64",
    "profile": "ordinary", "mode": "simulated",
    "version": "0.2.0", "sha256": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
    "seconds": 14, "misclicks": 0,
    "evidence": {
      "source": "fixture", "sha256": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
      "summary": "模拟来源和包记录，未启动桌面"
    },
    "steps": [{"action": "verify-source", "outcome": "ok", "observed": "对上模拟包校验单"}]
  }]
}
```

| 字段 | 填法 |
| --- | --- |
| `case` | `cold` 冷机、`upgrade` 升级、`first-play` 第一次开玩、`resume` 断线续局、`shift` 换一班、`replay` 找回放、`restore` 恢复原档 |
| `id`、`input`、`session` | 自造小写短别名（以字母开头，最多 32 位，可含数字和 `-`）。`input` 为同一测试输入用的别名，`session` 为环境会话别名，冷机和旧版环境不得共用 |
| `environment` | `clean-win-x64`、`upgrade-win-x64` 或 `win-x64`；`cold` 和 `upgrade` 各须匹配自己的环境 |
| `mode`、`evidence` | 实际从候选包人手操作是 `actual` / `native-ui`；夹具和静态检查是 `simulated` / `fixture` 或 `static-audit`。SHA-256 指候选包或对应的**脱敏证据**，二者不同。每条证据应按路线、尝试单独摘录，不复制之前的记录 |
| `seconds`、`misclicks` | 从该路线入口到完成或停止的有效整秒（最少 1 秒；包括程序等待，不含外部休息），以及误触操作总数 |
| `steps` | 按 `--steps` 的编号和顺序；`outcome` 取 `ok`、`failed`、`recovered`，`observed` 填实际结果，恢复时说明恢复到了哪里 |
| `baseline` | 只在 `upgrade` 填 `{"version":"旧项目版本","sha256":"旧版完整 ZIP 摘要"}` |
| `retest_of` | 复验时引用同路线、同输入、同环境、同模式及同旧包中尚未复验的失败尝试 `id`。留原记录。换候选包须重走，不沿用旧观察 |

证据只写匿名短句和可比对的 SHA-256。不要放个人截图、私密日志、地址、密码、账号名、UID 或真实存档。对照内容可用测试槽、关键进度和脱敏摘要。校验器不打开证据、不访问账户、不读游戏目录，也不能验证手填记录的真实性。复核人对照本地脱敏证据后再放行。

## 只读核对

用开发环境的 Python 3 运行核对工具，不在冷机安装开发工具。PowerShell 7 示例：

```powershell
python -I -X utf8 -B scripts/release-readiness.py --steps cold
Get-Content -Raw -LiteralPath .\release-note.json | python -I -X utf8 -B scripts/release-readiness.py --version v0.2.0 --sha256 $candidateZipSha256
```

退出 `0`：七项有通过的真实记录，且没有待复验的真实失败。退出 `1`：缺项或真实阻断，输出复验入口。退出 `2`：记录不合格，例如候选包不一致、重复记录或输入不合格式。完成率包含保留的真实失败，同一条证据只计一次；通过用时取中位数；误触和恢复报告取真实尝试。该工具不启动程序、构建、改文件或发版，任何标为稳定的发行都仍需人工批准。
