# APK 改包工作流（apk-build）

> 状态：工具链已实现（`tools/apk-build`，纯 Rust），端到端在 fixture APK 上验证「重写 → 对齐 → v2/v3 签名 → 自校验 → build.json」，并通过 **Java apksig 反验**与 `apktool d` 解码复核；
> **真机安装未验证**（本机无 adb/模拟器），对应 `build.json.device_install_verified = false`。
> 本文是 `docs/research/04-client-protocol.md:177` 所指的「免 hook 改包」路线落地说明。

## 0. 结论速览

- 目标不是重编译游戏，而是**就地改包**：换包名、改 `networkSecurityConfig`、注入自定义 CA、追加可选的模块 dex/payload，然后重新签名。
- 客户端侧的 TLS 信任问题由「`res/xml/arklocal_network.xml` + `res/raw/arklocal_ca.pem`」解决：登录/热更域名走 `domain-config`，信任本地 CA（可选同时信任系统锚）。
- **`network_config` 的 MD5-RSA 应用层验签是另一道门槛**，改 CA 只解决 TLS，不解决它；免 hook 需要换客户端内置公钥（本管线未实现，见 §8）。
- 不依赖 Android SDK / aapt / d8 / apksigner：Java 模块与 dex 由调用方预先构建并以 `--module-apk` / `--dex` 传入；签名用纯 Rust 实现 APK Signature Scheme v2 + v3（跳过 v1，`minSdk = 28`）。
- 参照实现是 LocalArk `build.py` r49 的 `build_game` 阶段；本仓按 Rust 重写并加可复核的 `build.json`。

## 1. 适用对象与前置条件

| 项 | 值 |
| --- | --- |
| 目标客户端 | 官服 2.7.91 / `versionCode 210` |
| 官方 APK 长度/SHA-256 | 约 1.5 GB / `241ef60e814e872c88883f3d84005d503ba5ef6f4d70e65886c00f59662498a6`（以 `--expect-sha256` 固定） |
| 旧包名 → 新包名 | `com.hypergryph.arknights` → `com.hypergryph.arknights.localtest` |
| 平台下限 | `minSdk 28`（v3 签名的 `minSdkVersion` 字段；不生成 v1/JAR 签名） |
| 对齐 | `zipalign -p 4` 语义（未压缩条目 data 起始 4 字节对齐） |

约束：

- **APK 与游戏资源不进仓库**（体积 + 版权）。本仓只提供工具；官方 APK 需自备，并先用 `--expect-sha256` 钉住版本，避免拿错包。
- 改包仅供**本地测试**，不得分发；官服客户端与资源的授权以官方条款为准。
- Windows 下若后续引入原生工具（d8/aapt/apksigner），工作目录必须是 ASCII 路径；本管线本身对路径无此限制。

## 2. 与 LocalArk `build.py` r49 的对应关系

| LocalArk 阶段 | 本仓等价物 | 差异 |
| --- | --- | --- |
| `dependencies.json` 校验 | `--expect-sha256` + 输入身份检查 | 只钉输入 APK；不管理 JDK/SDK 依赖 |
| `compile_module.py`（编译 Java 模块） | 无 | 调用方传入已构建的 module APK / dex / payload |
| `runtime_payload.prepare` | `--stored NAME=PATH` / `--asset NAME=PATH` | 不生成 payload；只负责装进 zip |
| `signing_key`（keytool PKCS#12） | `apk-build keygen`（PKCS#8 PEM + 自签 X.509） | 纯 Rust；身份可复用/可审计 |
| `build_game`（manifest/arsc/NSC/zip 重写） | `axml` / `arsc` / `nsc` / `zip` 模块 | 逐字节对照 Python 参考实现（oracle） |
| `zipalign -p 4` | `zip::align` | 纯 Rust 重写 local header extra 与中央目录 |
| apksig（v1+v2+v3） | `sign` 模块（v2+v3） | 无 v1；`minSdk 28` 可安装；oracle 用 Java apksig 反验 |
| `build.json`（含 `gameplayVerified=false`） | `build.json`（含 `device_install_verified=false`） | 字段更细：逐成员摘要、每条检查的结果与证据 |

## 3. 输入清单

```text
official.apk                  # 官服原包（钉 SHA-256）
module.apk                    # 可选：Xposed/LSPosed 模块 APK（stored 注入 assets/arklocal/module.apk）
classes7.dex ...              # 可选：追加的 dex（自动续号为 classesN.dex）
payload.zip / *.json / ...    # 可选：任意 assets（--stored / --asset）
identity/sign-key.pem         # 首次 build 自动生成，之后复用（换身份 = 换签名 = 需卸载重装）
identity/sign-cert.pem
identity/ca-key.pem           # 注入给客户端信任的 CA（服务端 TLS 用它签发）
identity/ca-cert.pem
```

## 4. 命令

```powershell
# 1) 生成签名身份与 CA（只需一次；--force 覆盖会改变签名，需卸载重装）
cargo xtask run apk-build keygen --out-dir tmp/apk-build/identity

# 2) 改包（示例：注入模块 + 追加 dex + 一个 stored payload + bootstrap 组件）
cargo xtask run apk-build build `
  --input <official.apk> `
  --output dist/DoctorateNext-local.apk `
  --expect-sha256 241ef60e814e872c88883f3d84005d503ba5ef6f4d70e65886c00f59662498a6 `
  --expect-version-code 210 --expect-version-name 2.7.91 `
  --module-apk tmp/module.apk `
  --dex tmp/classes7.dex `
  --provider com.example.bootstrap.BootstrapProvider `
  --activity com.example.bootstrap.ExportActivity `
  --stored assets/arklocal/payload.zip=tmp/payload.zip `
  --host 127.0.0.1 --host localhost --host as.hypergryph.com

# 3) 复核签名/对齐/manifest（可对交付文件离线跑）
cargo xtask run apk-build verify --apk dist/DoctorateNext-local.apk `
  --report dist/DoctorateNext-local.apk.build.json

# 4) 查看 manifest/resources/签名事实
cargo xtask run apk-build inspect --apk dist/DoctorateNext-local.apk
```

`build` 退出码非 0 表示至少一条 `checks` 失败（报告仍会写出，便于诊断）；`verify` 退出码非 0 表示签名/对齐/manifest/报告对不上。

`--host` 一旦传入就**替换**默认域名列表（默认：`127.0.0.1`、`localhost`、`as.hypergryph.com`、`game-config.hypergryph.com`、`ak-conf.hypergryph.com`）；本地只连回环时可只传 `--host 127.0.0.1`。

## 5. 管线各阶段

### 5.1 `AndroidManifest.xml`（`src/axml.rs`）

只重建字符串池，其余 chunk 原样拷贝；编辑规则与 LocalArk `manifest_clone.py` 一致：

| 位置 | 规则 |
| --- | --- |
| `manifest/@package` | 恰好 1 处，`old → new`（找不到或不止 1 处就报错） |
| `application`/`activity` 的 `label` | 所有与原 label 同值的字符串统一改成 `--label`（默认「明日方舟 本地测试」） |
| `name`/`permission`/`readPermission`/`writePermission` | 以 `old + ".permission."` 开头，或等于 `old + ".DYNAMIC_RECEIVER_NOT_EXPORTED_PERMISSION"` → 前缀换 `new` |
| `action`/`category` 的 `name` | 等于 `old` → `new` |
| 组件 `name` | 以 `.` 开头 → `old + name`；不含 `.` → `old + "." + name`（**Java 类名不随包名改**） |
| `authorities` | 含 `old` → 替换；否则追加 `.arklocaltest` |
| `taskAffinity` / `process` | 前缀 `old` → `new` |

另外两个编辑：

- `append_components`：在 `<application>` 结束标签前插入组件（属性按资源 id 排序；扩展 `0x0180` 资源 id 映射）。CLI 用 `--provider <class>`（`exported=false`、`authorities=<new_package>.arklocal.bootstrap`、`initOrder=1999`）和 `--activity <class>`（`exported=false`、`theme=@0x01030010`）触发，对应 LocalArk 的 `BootstrapProvider` / `ExportActivity`；不传这两个参数时不注入任何组件。
- `set_application_attr`：把 `<application android:networkSecurityConfig>` 指到 §5.3 生成的资源 id；原包没有该属性时（部分第三方 APK）插一条新属性，已有属性时原地覆盖引用值。KernelSU/APatch fixture 实测均已有该属性（走覆盖分支），新增分支由单测覆盖。

### 5.2 `resources.arsc`（`src/arsc.rs`）

- `rename_package`：package 头的 128 UTF-16 包名字段改写（资源 id 高字节不变）。
- `add_file_resource("res/raw/arklocal_ca.pem", "arklocal_ca")`：全局字符串池追加路径、`raw` 类型 `typeSpec.entryCount + 1`、默认 config 的 `type` 追加一条 file 引用、key 池追加 key。新资源 id = `(package_id << 24) | (raw_type_id << 16) | 旧 entryCount`（官服实测落在 `0x7f0e_0002` 一类）。
  - 若目标表没有 `raw` 类型（例如本机的 KernelSU/APatch fixture），回退到 `res/xml/arklocal_ca.pem`（`xml` 是文件资源类型；`certificates src` 只关心 file 资源引用，运行期不检查类型）。官服路径仍 raw 优先，与 LocalArk 一致。
- `redirect_file_resource`：把既有 `res/xml/network_security_config.xml` 文件条目的路径字符串改成 `res/xml/arklocal_network.xml`（资源 id 不变，所以旧 manifest 引用即使没改也指向新内容）。
- `FLAG_SPARSE` / `FLAG_OFFSET16` 出现即 fail-closed，不做猜测。

### 5.3 `network_security_config`（`src/nsc.rs`）

手写二进制 AXML（不经过 aapt），结构：

```xml
<network-security-config>
  <base-config cleartextTrafficPermitted="true">
    <trust-anchors>
      <certificates src="system"/>
      <certificates src="@raw/arklocal_ca"/>
    </trust-anchors>
  </base-config>
  <domain-config>
    <domain includeSubdomains="false">127.0.0.1</domain>
    <!-- 每个 --host 一条 -->
    <trust-anchors>
      <certificates src="@raw/arklocal_ca"/>
      <certificates src="system"/>
    </trust-anchors>
  </domain-config>
</network-security-config>
```

- `base-config` 允许明文 HTTP：本地服务端早期端点可以直接 `http://127.0.0.1:port`。
- `domain-config` 覆盖登录/热更域名：这些域名的 TLS 证书只需由注入的 CA 签发，客户端就会信任（不需要系统装 CA，也不需要 root）。
- `--no-system-anchors` 可去掉系统锚（更严格，但会让未被覆盖的域名全部失败）。

### 5.4 zip 重写与对齐（`src/zip.rs`）

1. 按中央目录顺序**流式**拷贝成员（不整包进内存），逐成员算 SHA-256；
2. 删除旧签名：`META-INF/MANIFEST.MF`、`*.SF`、`*.RSA`、`*.DSA`、`*.EC`；
3. 替换 `AndroidManifest.xml` / `resources.arsc`；追加 `classesN.dex`、`assets/arklocal/module.apk`（stored）、payload、NSC 与 CA；
4. 对齐到 4 字节（只改 header/extra 与偏移，不改成员内容），**签名必须发生在对齐之后**（签名块覆盖中央目录，签完再对齐会破坏签名）；
5. 写完用 `verify_members` 重算全部成员摘要，与第 1 步记录比对。

### 5.5 签名（`src/sign.rs`）

- 自签 RSA-2048 身份（PKCS#8 PEM 私钥 + X.509 v3 证书，`CN` 由 `keygen --subject` 指定），首次构建自动生成；
- 同时生成 APK Signature Scheme **v2**（block id `0x7109871a`）与 **v3**（`0xf05368c0`）块，插在中央目录之前，并回填 EOCD 的 CD offset；
- digest = 各成员解压数据（中央目录顺序）+ 中央目录 + 回填后的 EOCD，SHA-256；签名算法 `0x0103`（RSASSA-PKCS1-v1_5 + SHA-256）；
- 不生成 v1：`minSdk 28` 的 Android 7.0+ 只用 v2/v3；这也让「改 dex/改 manifest」不存在 v1 摘要不一致问题。

## 6. `build.json`

路径：输出 APK 同名 + `.build.json`（如 `dist/DoctorateNext-local.apk.build.json`）。关键字段：

| 字段 | 含义 |
| --- | --- |
| `input_apk` / `input_sha256` | 输入身份（应与 `--expect-sha256` 相同） |
| `output_apk` / `output_sha256` / `output_bytes` | 产物身份 |
| `package` / `version_code` / `version_name` | **从产物重新解析**，不是抄输入 |
| `retained_members` / `dex_sha256` / `module_sha256` | 保留成员数、追加 dex/模块摘要 |
| `manifest_edits` | 实际发生的 manifest 编辑（`tag@attr: before -> after`） |
| `ca_resource_id` / `nsc_resource_id` / `nsc_hosts` | 资源 id 与覆盖域名，便于回查 |
| `signer_cert_sha256` / `signature_v2` / `signature_v3` / `alignment` | 签名身份与方案覆盖 |
| `checks` | 每条检查的 `name/ok/detail`（见下） |
| `device_install_verified` | **只有真机安装过才为 true**；工具默认 false，不推断 |
| `created_at` | 构建时间（仅诊断，不参与可复现性） |

`checks` 至少覆盖：`input-sha256`、`manifest-version-code`、`manifest-version-name`、`zip-rewrite`、`zipalign`、`signature-v2`、`signature-v3`、`signer-cert`、`member-digests`、`signature-verify`、`output-alignment`、`manifest-package`、`manifest-nsc`、`nsc-member`。

## 7. 验证方法与 oracle

| 层 | 方法 | 位置 |
| --- | --- | --- |
| AXML 编辑 | 与 LocalArk `manifest_clone.py` / `append_components.py` 输出**逐字节**比较 | `tmp/apk-ref/`（不进仓库） |
| NSC | 与 `loopback_nsc.py` 输出逐字节比较 | 同上 |
| resources.arsc | 与 `append_raw_certificate.py` 输出逐字节比较 | 同上 |
| 签名 | Java apksig（`uber-apk-signer.jar --verify`）反验 v2/v3；`keytool -printcert` 解析证书 | `tmp/obs/.../uber-apk-signer.jar` |
| 结构 | `apktool d` 能解出改写后的 manifest/资源 | `tmp/obs/.../apktool.jar` |
| 真机 | 安装 + 启动 + 登录 | **未做**（无 adb/模拟器）；`device_install_verified` 保持 false |

`verify` 子命令可离线复核任意一次交付：签名块自校验、v2/v3、4 字节对齐、manifest 包名与 NSC 属性、以及与 `build.json` 的 SHA-256/证书身份比对。

实测记录（2026-11-06，fixture = KernelSU `v3.4.0` / 11.3 MiB，复制到 `tmp/fixtures/repack-input.apk`）：

- `apk-build build`（新包名 `com.rifsxd.ksunext.dtnext`、注入 provider/activity、`classes2.dex`、stored payload）：550 成员，546 源成员中 544 个逐字节保留（仅 `AndroidManifest.xml`、`resources.arsc` 被替换），全部 `checks` 通过，退出码 0。
- `apk-build verify`：`report-sha256` / `report-signer` 与产物一致；`cargo test -p apk-build` 共 71 个测试全绿（63 lib + 5 AXML oracle + 2 pipeline + 1 zip oracle）。
- **Java apksig**（`uber-apk-signer -a out.apk -y --skipZipAlign`）：`signature verified [v2, v3]`，证书 SHA-256 与 `build.json` 一致；`keytool -printcert` 可解析证书。
- `apktool d`（2.12.1）：解出 `package="com.rifsxd.ksunext.dtnext"`、`android:networkSecurityConfig="@xml/arklocal_network"`、注入的 provider/activity、新 label；`res/xml/arklocal_network.xml` 内容与 §5.3 一致。
- 逐阶段 oracle：`axml`/`nsc`/`arsc` 与 LocalArk Python 参考在 KernelSU + APatch 两个真实 manifest/arsc 上**逐字节一致**；`zip` 用独立 Python 解析器复核成员顺序、payload、压缩方法与 data offset。

## 8. 服务端配套（为什么改包还不够）

- **TLS**：客户端信任 `@raw/arklocal_ca` 之后，`https://as.hypergryph.com` 等域名只要由 `ca-key.pem` 签发的叶子证书服务即可，无需系统 CA/root；本地明文端点（`127.0.0.1`）也被 `base-config` 放行。
- **`network_config` 的 MD5-RSA 验签**（`docs/research/04-client-protocol.md:22,114`）是应用层硬门槛：`{sign, content}` 的 `sign` 用**客户端内置公钥**验。换 CA 只改 TLS 信任链，不改变这个公钥。
  - 免 hook 的完整解法需要：把客户端内置公钥替换成服务端私钥对应的公钥，或用配对私钥重签 `content`。**本管线尚未实现公钥替换**（那需要定位公钥所在 dex/so 并改写，属于另一项工作）；当前仍按「占位 sign + hook/换公钥」路线推进。
  - 因此本工具解决的是：**装得上、连得上、能信任本地证书**；不解决：**登录前的应用层验签**。
- 资源面（`/assetbundle` 等）与 `network_config` 端点属于服务端工作，不在本工具内；本文只固定客户端侧的信任与身份。

## 9. 未验证 / 风险

| # | 事项 | 现状 | 影响 |
| ---: | --- | --- | --- |
| 1 | **真机安装/启动/登录** | 未验证（无 adb、模拟器未跑） | `device_install_verified=false`；安装兼容性需实测 |
| 2 | **官方 1.5 GB 包实测** | 只在 6–13 MB 真实 APK fixture 上端到端跑通 | 大包/`ZIP64` 条目、内存与耗时待实测 |
| 3 | **v1 签名缺失** | 有意不做（`minSdk 28`） | Android < 7.0 无法安装；与本项目目标无关 |
| 4 | **v3.1 / 旋转密钥** | 未实现 | 官服若启用 v3.1 校验（API 33+ 可选）不影响安装，但极端 ROM 可能要求 |
| 5 | **`network_config` 真验签** | 未实现（见 §8） | 不换公钥/hook 时仍卡在登录前置 |
| 6 | **Xposed 模块注入** | 仅把 module APK 作为 stored 成员放进 `assets/`，不负责加载 | 需要 LSPosed/框架侧配合；`gameplayVerified` 类断言一律不写 true |
| 7 | **签名身份丢失** | 换 `identity/` = 换签名 | 必须卸载旧包才能覆盖安装；请备份 `identity/` |
| 8 | **重复打包同一产物** | 对已改过的 APK 再 build 会失败（新增成员与既有成员同名，`zip::rewrite` 报错） | 输入必须是原始官服包；本工具不做幂等重打包 |

## 10. 复核命令（只读）

```powershell
# 产物身份 + 签名 + 对齐 + manifest（不依赖构建目录）
cargo xtask run apk-build verify --apk dist/DoctorateNext-local.apk --report dist/DoctorateNext-local.apk.build.json

# 外部 oracle：Java apksig 反验 v2/v3
cmd /c "java -jar tmp\obs\OpenBachelorG-master\uber-apk-signer.jar -a dist\DoctorateNext-local.apk --verify > tmp\verify.log 2>&1"
Select-String -Path tmp\verify.log -Pattern 'Verifies|v2|v3'

# 解析证书
keytool -printcert -file tmp/apk-build/identity/sign-cert.pem
```
