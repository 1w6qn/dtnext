# 第三方组件与许可

Windows 桌面发行包另含微软发布的 [PowerShell 自包含版](https://github.com/PowerShell/PowerShell/releases)；原始许可及依赖说明随运行环境保留在 `runtime/pwsh/LICENSE.txt` 和 `runtime/pwsh/ThirdPartyNotices.txt`。版本、下载来源和 SHA-256 记录在发行清单中。

本表按两个 Cargo.lock 和默认功能列出 x86_64 依赖，包含间接依赖、构建工具和开发依赖。Windows 与 Linux 指主工作区的 GNU 目标，GPUI 指桌面端的 Windows MSVC 目标。单个发行包只使用其中一部分。

组件链接指向对应版本的 crates.io 页面。许可表达式沿用上游声明，版权和许可全文见各版本源码。GPUI 使用本地修补的 proc-macro-error2 2.0.1，将 proc_macro 公开以修复重导出兼容性问题。桌面包附带补丁说明及 MIT、Apache-2.0 许可原文。

更新依赖后在仓库根目录运行 `cargo xtask release third-party` 重新生成。

| 组件与版本 | 上游许可 | 目标 |
| --- | --- | --- |
| [adler2 2.0.1](https://crates.io/crates/adler2/2.0.1) | `0BSD OR MIT OR Apache-2.0` | Windows、Linux、GPUI |
| [aes 0.8.4](https://crates.io/crates/aes/0.8.4) | `MIT OR Apache-2.0` | Windows、Linux |
| [ahash 0.8.15](https://crates.io/crates/ahash/0.8.15) | `MIT OR Apache-2.0` | GPUI |
| [ahash 0.8.16](https://crates.io/crates/ahash/0.8.16) | `MIT OR Apache-2.0` | Windows、Linux |
| [aho-corasick 1.1.5](https://crates.io/crates/aho-corasick/1.1.5) | `Unlicense OR MIT` | Windows、Linux、GPUI |
| [aligned-vec 0.6.4](https://crates.io/crates/aligned-vec/0.6.4) | `MIT` | GPUI |
| [aligned 0.4.3](https://crates.io/crates/aligned/0.4.3) | `MIT OR Apache-2.0` | GPUI |
| [allocator-api2 0.2.22](https://crates.io/crates/allocator-api2/0.2.22) | `MIT OR Apache-2.0` | Windows、Linux、GPUI |
| [anstream 1.0.0](https://crates.io/crates/anstream/1.0.0) | `MIT OR Apache-2.0` | Windows、Linux |
| [anstyle-parse 1.0.0](https://crates.io/crates/anstyle-parse/1.0.0) | `MIT OR Apache-2.0` | Windows、Linux |
| [anstyle-query 1.1.5](https://crates.io/crates/anstyle-query/1.1.5) | `MIT OR Apache-2.0` | Windows、Linux |
| [anstyle-wincon 3.0.11](https://crates.io/crates/anstyle-wincon/3.0.11) | `MIT OR Apache-2.0` | Windows |
| [anstyle 1.0.14](https://crates.io/crates/anstyle/1.0.14) | `MIT OR Apache-2.0` | Windows、Linux |
| [anyhow 1.0.104](https://crates.io/crates/anyhow/1.0.104) | `MIT OR Apache-2.0` | Windows、Linux |
| [anyhow 1.0.105](https://crates.io/crates/anyhow/1.0.105) | `MIT OR Apache-2.0` | GPUI |
| [ar_archive_writer 0.5.5](https://crates.io/crates/ar_archive_writer/0.5.5) | `Apache-2.0 WITH LLVM-exception` | GPUI |
| [arc-swap 1.9.5](https://crates.io/crates/arc-swap/1.9.5) | `MIT OR Apache-2.0` | GPUI |
| [arg_enum_proc_macro 0.3.4](https://crates.io/crates/arg_enum_proc_macro/0.3.4) | `MIT` | GPUI |
| [arrayref 0.3.9](https://crates.io/crates/arrayref/0.3.9) | `BSD-2-Clause` | GPUI |
| [arrayvec 0.7.9](https://crates.io/crates/arrayvec/0.7.9) | `MIT OR Apache-2.0` | GPUI |
| [as-slice 0.2.1](https://crates.io/crates/as-slice/0.2.1) | `MIT OR Apache-2.0` | GPUI |
| [ash-window 0.13.0](https://crates.io/crates/ash-window/0.13.0) | `MIT OR Apache-2.0` | GPUI |
| [ash 0.38.0+1.3.281](https://crates.io/crates/ash/0.38.0+1.3.281) | `MIT OR Apache-2.0` | GPUI |
| [async_zip 0.0.17](https://crates.io/crates/async_zip/0.0.17) | `MIT` | GPUI |
| [async-channel 1.9.0](https://crates.io/crates/async-channel/1.9.0) | `Apache-2.0 OR MIT` | GPUI |
| [async-channel 2.5.0](https://crates.io/crates/async-channel/2.5.0) | `Apache-2.0 OR MIT` | GPUI |
| [async-compression 0.4.52](https://crates.io/crates/async-compression/0.4.52) | `MIT OR Apache-2.0` | Windows、Linux |
| [async-compression 0.4.54](https://crates.io/crates/async-compression/0.4.54) | `MIT OR Apache-2.0` | GPUI |
| [async-executor 1.14.1](https://crates.io/crates/async-executor/1.14.1) | `Apache-2.0 OR MIT` | GPUI |
| [async-fs 2.2.0](https://crates.io/crates/async-fs/2.2.0) | `Apache-2.0 OR MIT` | GPUI |
| [async-global-executor 2.4.1](https://crates.io/crates/async-global-executor/2.4.1) | `Apache-2.0 OR MIT` | GPUI |
| [async-io 2.6.0](https://crates.io/crates/async-io/2.6.0) | `Apache-2.0 OR MIT` | GPUI |
| [async-lock 3.5.0](https://crates.io/crates/async-lock/3.5.0) | `Apache-2.0 OR MIT` | GPUI |
| [async-net 2.0.0](https://crates.io/crates/async-net/2.0.0) | `Apache-2.0 OR MIT` | GPUI |
| [async-process 2.5.0](https://crates.io/crates/async-process/2.5.0) | `Apache-2.0 OR MIT` | GPUI |
| [async-std 1.13.2](https://crates.io/crates/async-std/1.13.2) | `Apache-2.0 OR MIT` | GPUI |
| [async-task 4.7.1](https://crates.io/crates/async-task/4.7.1) | `Apache-2.0 OR MIT` | GPUI |
| [atomic-waker 1.1.2](https://crates.io/crates/atomic-waker/1.1.2) | `Apache-2.0 OR MIT` | Windows、Linux、GPUI |
| [atomic 0.5.3](https://crates.io/crates/atomic/0.5.3) | `Apache-2.0/MIT` | GPUI |
| [autocfg 1.5.1](https://crates.io/crates/autocfg/1.5.1) | `Apache-2.0 OR MIT` | Windows、Linux、GPUI |
| [av-scenechange 0.14.1](https://crates.io/crates/av-scenechange/0.14.1) | `MIT` | GPUI |
| [av1-grain 0.2.5](https://crates.io/crates/av1-grain/0.2.5) | `BSD-2-Clause` | GPUI |
| [avif-serialize 0.8.9](https://crates.io/crates/avif-serialize/0.8.9) | `BSD-3-Clause` | GPUI |
| [base62 2.2.6](https://crates.io/crates/base62/2.2.6) | `MIT` | GPUI |
| [base64 0.22.1](https://crates.io/crates/base64/0.22.1) | `MIT OR Apache-2.0` | Windows、Linux、GPUI |
| [base64 0.23.1](https://crates.io/crates/base64/0.23.1) | `MIT OR Apache-2.0` | Windows、Linux、GPUI |
| [base64ct 1.8.3](https://crates.io/crates/base64ct/1.8.3) | `Apache-2.0 OR MIT` | Windows、Linux |
| [bcdec_rs 0.2.0](https://crates.io/crates/bcdec_rs/0.2.0) | `MIT` | GPUI |
| [bit_field 0.10.4](https://crates.io/crates/bit_field/0.10.4) | `MIT OR Apache-2.0` | GPUI |
| [bit-set 0.8.0](https://crates.io/crates/bit-set/0.8.0) | `Apache-2.0 OR MIT` | GPUI |
| [bit-vec 0.8.0](https://crates.io/crates/bit-vec/0.8.0) | `Apache-2.0 OR MIT` | GPUI |
| [bitflags 1.3.2](https://crates.io/crates/bitflags/1.3.2) | `MIT/Apache-2.0` | GPUI |
| [bitflags 2.13.2](https://crates.io/crates/bitflags/2.13.2) | `MIT OR Apache-2.0` | Windows、Linux、GPUI |
| [bitstream-io 4.10.0](https://crates.io/crates/bitstream-io/4.10.0) | `MIT/Apache-2.0` | GPUI |
| [blade-graphics 0.7.1](https://crates.io/crates/blade-graphics/0.7.1) | `MIT` | GPUI |
| [blade-macros 0.3.0](https://crates.io/crates/blade-macros/0.3.0) | `MIT` | GPUI |
| [blade-util 0.3.0](https://crates.io/crates/blade-util/0.3.0) | `MIT` | GPUI |
| [block-buffer 0.10.4](https://crates.io/crates/block-buffer/0.10.4) | `MIT OR Apache-2.0` | Windows、Linux、GPUI |
| [block-buffer 0.12.1](https://crates.io/crates/block-buffer/0.12.1) | `MIT OR Apache-2.0` | GPUI |
| [block-padding 0.3.3](https://crates.io/crates/block-padding/0.3.3) | `MIT OR Apache-2.0` | Windows、Linux |
| [blocking 1.7.0](https://crates.io/crates/blocking/1.7.0) | `Apache-2.0 OR MIT` | GPUI |
| [bstr 1.14.0](https://crates.io/crates/bstr/1.14.0) | `MIT OR Apache-2.0` | GPUI |
| [built 0.8.1](https://crates.io/crates/built/0.8.1) | `MIT` | GPUI |
| [bumpalo 3.20.3](https://crates.io/crates/bumpalo/3.20.3) | `MIT OR Apache-2.0` | Windows、Linux |
| [bumpalo 3.20.4](https://crates.io/crates/bumpalo/3.20.4) | `MIT OR Apache-2.0` | GPUI |
| [bytemuck_derive 1.12.1](https://crates.io/crates/bytemuck_derive/1.12.1) | `Zlib OR Apache-2.0 OR MIT` | GPUI |
| [bytemuck 1.25.2](https://crates.io/crates/bytemuck/1.25.2) | `Zlib OR Apache-2.0 OR MIT` | GPUI |
| [byteorder-lite 0.1.0](https://crates.io/crates/byteorder-lite/0.1.0) | `Unlicense OR MIT` | GPUI |
| [byteorder 1.5.0](https://crates.io/crates/byteorder/1.5.0) | `Unlicense OR MIT` | Windows、Linux |
| [bytes 1.12.1](https://crates.io/crates/bytes/1.12.1) | `MIT` | Windows、Linux |
| [bytes 1.12.2](https://crates.io/crates/bytes/1.12.2) | `MIT` | GPUI |
| [cbc 0.1.2](https://crates.io/crates/cbc/0.1.2) | `MIT OR Apache-2.0` | Windows、Linux |
| [cc 1.11.2](https://crates.io/crates/cc/1.11.2) | `MIT OR Apache-2.0` | Windows、Linux |
| [cc 1.12.0](https://crates.io/crates/cc/1.12.0) | `MIT OR Apache-2.0` | GPUI |
| [cfg_aliases 0.2.2](https://crates.io/crates/cfg_aliases/0.2.2) | `MIT` | Windows、Linux、GPUI |
| [cfg-if 1.0.5](https://crates.io/crates/cfg-if/1.0.5) | `MIT OR Apache-2.0` | Windows、Linux、GPUI |
| [chacha20 0.10.2](https://crates.io/crates/chacha20/0.10.2) | `MIT OR Apache-2.0` | Windows、Linux、GPUI |
| [chrono 0.4.45](https://crates.io/crates/chrono/0.4.45) | `MIT OR Apache-2.0` | GPUI |
| [cipher 0.4.4](https://crates.io/crates/cipher/0.4.4) | `MIT OR Apache-2.0` | Windows、Linux |
| [clap_builder 4.6.7](https://crates.io/crates/clap_builder/4.6.7) | `MIT OR Apache-2.0` | Windows、Linux |
| [clap_derive 4.6.7](https://crates.io/crates/clap_derive/4.6.7) | `MIT OR Apache-2.0` | Windows、Linux |
| [clap_lex 1.1.1](https://crates.io/crates/clap_lex/1.1.1) | `MIT OR Apache-2.0` | Windows、Linux |
| [clap 4.6.7](https://crates.io/crates/clap/4.6.7) | `MIT OR Apache-2.0` | Windows、Linux |
| [codespan-reporting 0.12.0](https://crates.io/crates/codespan-reporting/0.12.0) | `Apache-2.0` | GPUI |
| [color_quant 1.1.0](https://crates.io/crates/color_quant/1.1.0) | `MIT` | GPUI |
| [colorchoice 1.0.5](https://crates.io/crates/colorchoice/1.0.5) | `MIT OR Apache-2.0` | Windows、Linux |
| [compression-codecs 0.4.47](https://crates.io/crates/compression-codecs/0.4.47) | `MIT OR Apache-2.0` | Windows、Linux |
| [compression-codecs 0.4.49](https://crates.io/crates/compression-codecs/0.4.49) | `MIT OR Apache-2.0` | GPUI |
| [compression-core 0.4.34](https://crates.io/crates/compression-core/0.4.34) | `MIT OR Apache-2.0` | Windows、Linux、GPUI |
| [concurrent-queue 2.5.0](https://crates.io/crates/concurrent-queue/2.5.0) | `Apache-2.0 OR MIT` | GPUI |
| [const-oid 0.10.3](https://crates.io/crates/const-oid/0.10.3) | `Apache-2.0 OR MIT` | GPUI |
| [const-oid 0.9.6](https://crates.io/crates/const-oid/0.9.6) | `Apache-2.0 OR MIT` | Windows、Linux |
| [const-random-macro 0.1.18](https://crates.io/crates/const-random-macro/0.1.18) | `MIT OR Apache-2.0` | GPUI |
| [const-random 0.1.20](https://crates.io/crates/const-random/0.1.20) | `MIT OR Apache-2.0` | GPUI |
| [convert_case 0.4.0](https://crates.io/crates/convert_case/0.4.0) | `MIT` | GPUI |
| [core_detect 1.0.0](https://crates.io/crates/core_detect/1.0.0) | `MIT/Apache-2.0` | GPUI |
| [core_maths 0.1.1](https://crates.io/crates/core_maths/0.1.1) | `MIT` | GPUI |
| [cpufeatures 0.2.17](https://crates.io/crates/cpufeatures/0.2.17) | `MIT OR Apache-2.0` | Windows、Linux、GPUI |
| [cpufeatures 0.3.1](https://crates.io/crates/cpufeatures/0.3.1) | `MIT OR Apache-2.0` | Windows、Linux、GPUI |
| [crc32fast 1.5.4](https://crates.io/crates/crc32fast/1.5.4) | `MIT OR Apache-2.0` | Windows、Linux |
| [crc32fast 1.5.6](https://crates.io/crates/crc32fast/1.5.6) | `MIT OR Apache-2.0` | GPUI |
| [crossbeam-channel 0.5.17](https://crates.io/crates/crossbeam-channel/0.5.17) | `MIT OR Apache-2.0` | Windows、Linux |
| [crossbeam-deque 0.8.8](https://crates.io/crates/crossbeam-deque/0.8.8) | `MIT OR Apache-2.0` | GPUI |
| [crossbeam-epoch 0.9.21](https://crates.io/crates/crossbeam-epoch/0.9.21) | `MIT OR Apache-2.0` | GPUI |
| [crossbeam-queue 0.3.14](https://crates.io/crates/crossbeam-queue/0.3.14) | `MIT OR Apache-2.0` | GPUI |
| [crossbeam-utils 0.8.23](https://crates.io/crates/crossbeam-utils/0.8.23) | `MIT OR Apache-2.0` | Windows、Linux、GPUI |
| [crunchy 0.2.4](https://crates.io/crates/crunchy/0.2.4) | `MIT` | GPUI |
| [crypto-common 0.1.7](https://crates.io/crates/crypto-common/0.1.7) | `MIT OR Apache-2.0` | Windows、Linux、GPUI |
| [crypto-common 0.2.2](https://crates.io/crates/crypto-common/0.2.2) | `MIT OR Apache-2.0` | GPUI |
| [ctor-proc-macro 0.0.6](https://crates.io/crates/ctor-proc-macro/0.0.6) | `Apache-2.0 OR MIT` | GPUI |
| [ctor 0.4.3](https://crates.io/crates/ctor/0.4.3) | `Apache-2.0 OR MIT` | GPUI |
| [data-url 0.3.2](https://crates.io/crates/data-url/0.3.2) | `MIT OR Apache-2.0` | GPUI |
| [deflate64 0.1.12](https://crates.io/crates/deflate64/0.1.12) | `MIT` | GPUI |
| [der_derive 0.7.3](https://crates.io/crates/der_derive/0.7.3) | `Apache-2.0 OR MIT` | Windows、Linux |
| [der 0.7.10](https://crates.io/crates/der/0.7.10) | `Apache-2.0 OR MIT` | Windows、Linux |
| [derive_more 0.99.20](https://crates.io/crates/derive_more/0.99.20) | `MIT` | GPUI |
| [digest 0.10.7](https://crates.io/crates/digest/0.10.7) | `MIT OR Apache-2.0` | Windows、Linux、GPUI |
| [digest 0.11.3](https://crates.io/crates/digest/0.11.3) | `MIT OR Apache-2.0` | GPUI |
| [dirs-sys 0.3.7](https://crates.io/crates/dirs-sys/0.3.7) | `MIT OR Apache-2.0` | GPUI |
| [dirs 4.0.0](https://crates.io/crates/dirs/4.0.0) | `MIT OR Apache-2.0` | GPUI |
| [displaydoc 0.2.7](https://crates.io/crates/displaydoc/0.2.7) | `MIT OR Apache-2.0` | Windows、Linux、GPUI |
| [dtor-proc-macro 0.0.5](https://crates.io/crates/dtor-proc-macro/0.0.5) | `Apache-2.0 OR MIT` | GPUI |
| [dtor 0.0.6](https://crates.io/crates/dtor/0.0.6) | `Apache-2.0 OR MIT` | GPUI |
| [dunce 1.0.5](https://crates.io/crates/dunce/1.0.5) | `CC0-1.0 OR MIT-0 OR Apache-2.0` | GPUI |
| [dyn-clone 1.0.20](https://crates.io/crates/dyn-clone/1.0.20) | `MIT OR Apache-2.0` | GPUI |
| [either 1.19.0](https://crates.io/crates/either/1.19.0) | `MIT OR Apache-2.0` | GPUI |
| [embed-resource 3.0.12](https://crates.io/crates/embed-resource/3.0.12) | `MIT` | GPUI |
| [encoding_rs 0.8.44](https://crates.io/crates/encoding_rs/0.8.44) | `(Apache-2.0 OR MIT) AND BSD-3-Clause` | GPUI |
| [enum-iterator-derive 1.5.0](https://crates.io/crates/enum-iterator-derive/1.5.0) | `0BSD` | GPUI |
| [enum-iterator 2.3.0](https://crates.io/crates/enum-iterator/2.3.0) | `0BSD` | GPUI |
| [equator-macro 0.4.2](https://crates.io/crates/equator-macro/0.4.2) | `MIT` | GPUI |
| [equator 0.4.2](https://crates.io/crates/equator/0.4.2) | `MIT` | GPUI |
| [equivalent 1.0.3](https://crates.io/crates/equivalent/1.0.3) | `Apache-2.0 OR MIT` | Windows、Linux、GPUI |
| [erased-serde 0.4.11](https://crates.io/crates/erased-serde/0.4.11) | `MIT OR Apache-2.0` | GPUI |
| [errno 0.3.15](https://crates.io/crates/errno/0.3.15) | `MIT OR Apache-2.0` | Linux、GPUI |
| [etagere 0.2.15](https://crates.io/crates/etagere/0.2.15) | `MIT/Apache-2.0` | GPUI |
| [euclid 0.22.14](https://crates.io/crates/euclid/0.22.14) | `MIT OR Apache-2.0` | GPUI |
| [event-listener-strategy 0.5.4](https://crates.io/crates/event-listener-strategy/0.5.4) | `Apache-2.0 OR MIT` | GPUI |
| [event-listener 2.5.3](https://crates.io/crates/event-listener/2.5.3) | `Apache-2.0 OR MIT` | GPUI |
| [event-listener 5.4.2](https://crates.io/crates/event-listener/5.4.2) | `Apache-2.0 OR MIT` | GPUI |
| [exr 1.74.3](https://crates.io/crates/exr/1.74.3) | `BSD-3-Clause` | GPUI |
| [fallible-iterator 0.3.0](https://crates.io/crates/fallible-iterator/0.3.0) | `MIT/Apache-2.0` | Windows、Linux |
| [fallible-streaming-iterator 0.1.9](https://crates.io/crates/fallible-streaming-iterator/0.1.9) | `MIT/Apache-2.0` | Windows、Linux |
| [fastrand 1.9.0](https://crates.io/crates/fastrand/1.9.0) | `Apache-2.0 OR MIT` | GPUI |
| [fastrand 2.5.0](https://crates.io/crates/fastrand/2.5.0) | `Apache-2.0 OR MIT` | Windows、Linux、GPUI |
| [fax 0.2.7](https://crates.io/crates/fax/0.2.7) | `MIT` | GPUI |
| [fdeflate 0.3.7](https://crates.io/crates/fdeflate/0.3.7) | `MIT OR Apache-2.0` | GPUI |
| [filetime 0.2.30](https://crates.io/crates/filetime/0.2.30) | `MIT/Apache-2.0` | GPUI |
| [find-msvc-tools 0.1.15](https://crates.io/crates/find-msvc-tools/0.1.15) | `MIT OR Apache-2.0` | Windows、Linux |
| [find-msvc-tools 0.1.16](https://crates.io/crates/find-msvc-tools/0.1.16) | `MIT OR Apache-2.0` | GPUI |
| [flagset 0.4.7](https://crates.io/crates/flagset/0.4.7) | `Apache-2.0` | Windows、Linux |
| [flate2 1.1.10](https://crates.io/crates/flate2/1.1.10) | `MIT OR Apache-2.0` | Windows、Linux |
| [flate2 1.1.11](https://crates.io/crates/flate2/1.1.11) | `MIT OR Apache-2.0` | GPUI |
| [float_next_after 1.0.0](https://crates.io/crates/float_next_after/1.0.0) | `MIT` | GPUI |
| [float-cmp 0.10.0](https://crates.io/crates/float-cmp/0.10.0) | `MIT` | Windows、Linux、GPUI |
| [float-cmp 0.9.0](https://crates.io/crates/float-cmp/0.9.0) | `MIT` | GPUI |
| [fluent-uri 0.1.4](https://crates.io/crates/fluent-uri/0.1.4) | `MIT` | GPUI |
| [flume 0.11.1](https://crates.io/crates/flume/0.11.1) | `Apache-2.0/MIT` | GPUI |
| [fnv 1.0.7](https://crates.io/crates/fnv/1.0.7) | `Apache-2.0 / MIT` | GPUI |
| [foldhash 0.1.5](https://crates.io/crates/foldhash/0.1.5) | `Zlib` | Windows、Linux、GPUI |
| [foldhash 0.2.0](https://crates.io/crates/foldhash/0.2.0) | `Zlib` | Windows、Linux、GPUI |
| [fontdb 0.23.0](https://crates.io/crates/fontdb/0.23.0) | `MIT` | GPUI |
| [form_urlencoded 1.2.2](https://crates.io/crates/form_urlencoded/1.2.2) | `MIT OR Apache-2.0` | Windows、Linux |
| [form_urlencoded 1.2.3](https://crates.io/crates/form_urlencoded/1.2.3) | `MIT OR Apache-2.0` | GPUI |
| [fs2 0.4.3](https://crates.io/crates/fs2/0.4.3) | `MIT/Apache-2.0` | Windows、Linux、GPUI |
| [futf 0.1.5](https://crates.io/crates/futf/0.1.5) | `MIT / Apache-2.0` | GPUI |
| [futures-channel 0.3.34](https://crates.io/crates/futures-channel/0.3.34) | `MIT OR Apache-2.0` | Windows、Linux、GPUI |
| [futures-core 0.3.34](https://crates.io/crates/futures-core/0.3.34) | `MIT OR Apache-2.0` | Windows、Linux、GPUI |
| [futures-executor 0.3.34](https://crates.io/crates/futures-executor/0.3.34) | `MIT OR Apache-2.0` | GPUI |
| [futures-io 0.3.34](https://crates.io/crates/futures-io/0.3.34) | `MIT OR Apache-2.0` | Windows、Linux、GPUI |
| [futures-lite 1.13.0](https://crates.io/crates/futures-lite/1.13.0) | `Apache-2.0 OR MIT` | GPUI |
| [futures-lite 2.7.0](https://crates.io/crates/futures-lite/2.7.0) | `Apache-2.0 OR MIT` | GPUI |
| [futures-macro 0.3.34](https://crates.io/crates/futures-macro/0.3.34) | `MIT OR Apache-2.0` | GPUI |
| [futures-sink 0.3.34](https://crates.io/crates/futures-sink/0.3.34) | `MIT OR Apache-2.0` | Windows、Linux、GPUI |
| [futures-task 0.3.34](https://crates.io/crates/futures-task/0.3.34) | `MIT OR Apache-2.0` | Windows、Linux、GPUI |
| [futures-util 0.3.34](https://crates.io/crates/futures-util/0.3.34) | `MIT OR Apache-2.0` | Windows、Linux、GPUI |
| [futures 0.3.34](https://crates.io/crates/futures/0.3.34) | `MIT OR Apache-2.0` | GPUI |
| [generic-array 0.14.7](https://crates.io/crates/generic-array/0.14.7) | `MIT` | Windows、Linux、GPUI |
| [getrandom 0.2.17](https://crates.io/crates/getrandom/0.2.17) | `MIT OR Apache-2.0` | Windows、Linux、GPUI |
| [getrandom 0.3.4](https://crates.io/crates/getrandom/0.3.4) | `MIT OR Apache-2.0` | GPUI |
| [getrandom 0.4.3](https://crates.io/crates/getrandom/0.4.3) | `MIT OR Apache-2.0` | Windows、Linux、GPUI |
| [gif 0.14.2](https://crates.io/crates/gif/0.14.2) | `MIT OR Apache-2.0` | GPUI |
| [glob 0.3.4](https://crates.io/crates/glob/0.3.4) | `MIT OR Apache-2.0` | GPUI |
| [globset 0.4.22](https://crates.io/crates/globset/0.4.22) | `Unlicense OR MIT` | GPUI |
| [globwalk 0.8.1](https://crates.io/crates/globwalk/0.8.1) | `MIT` | GPUI |
| [gpu-alloc-ash 0.7.1](https://crates.io/crates/gpu-alloc-ash/0.7.1) | `MIT OR Apache-2.0` | GPUI |
| [gpu-alloc-types 0.3.1](https://crates.io/crates/gpu-alloc-types/0.3.1) | `MIT OR Apache-2.0` | GPUI |
| [gpu-alloc 0.6.2](https://crates.io/crates/gpu-alloc/0.6.2) | `MIT OR Apache-2.0` | GPUI |
| [gpui_collections 0.2.2](https://crates.io/crates/gpui_collections/0.2.2) | `Apache-2.0` | GPUI |
| [gpui_derive_refineable 0.2.2](https://crates.io/crates/gpui_derive_refineable/0.2.2) | `Apache-2.0` | GPUI |
| [gpui_http_client 0.2.2](https://crates.io/crates/gpui_http_client/0.2.2) | `Apache-2.0` | GPUI |
| [gpui_perf 0.2.2](https://crates.io/crates/gpui_perf/0.2.2) | `Apache-2.0` | GPUI |
| [gpui_refineable 0.2.2](https://crates.io/crates/gpui_refineable/0.2.2) | `Apache-2.0` | GPUI |
| [gpui_semantic_version 0.2.2](https://crates.io/crates/gpui_semantic_version/0.2.2) | `Apache-2.0` | GPUI |
| [gpui_sum_tree 0.2.2](https://crates.io/crates/gpui_sum_tree/0.2.2) | `Apache-2.0` | GPUI |
| [gpui_util_macros 0.2.2](https://crates.io/crates/gpui_util_macros/0.2.2) | `Apache-2.0` | GPUI |
| [gpui_util 0.2.2](https://crates.io/crates/gpui_util/0.2.2) | `Apache-2.0` | GPUI |
| [gpui-component-macros 0.5.1](https://crates.io/crates/gpui-component-macros/0.5.1) | `Apache-2.0` | GPUI |
| [gpui-component 0.5.1](https://crates.io/crates/gpui-component/0.5.1) | `Apache-2.0` | GPUI |
| [gpui-macros 0.2.2](https://crates.io/crates/gpui-macros/0.2.2) | `Apache-2.0` | GPUI |
| [gpui 0.2.2](https://crates.io/crates/gpui/0.2.2) | `Apache-2.0` | GPUI |
| [grid 0.18.0](https://crates.io/crates/grid/0.18.0) | `MIT` | GPUI |
| [h2 0.4.21](https://crates.io/crates/h2/0.4.21) | `MIT` | GPUI |
| [half 2.7.1](https://crates.io/crates/half/2.7.1) | `MIT OR Apache-2.0` | GPUI |
| [halfbrown 0.2.5](https://crates.io/crates/halfbrown/0.2.5) | `Apache-2.0/MIT` | Windows、Linux、GPUI |
| [hashbrown 0.14.5](https://crates.io/crates/hashbrown/0.14.5) | `MIT OR Apache-2.0` | Windows、Linux、GPUI |
| [hashbrown 0.15.5](https://crates.io/crates/hashbrown/0.15.5) | `MIT OR Apache-2.0` | Windows、Linux、GPUI |
| [hashbrown 0.17.1](https://crates.io/crates/hashbrown/0.17.1) | `MIT OR Apache-2.0` | Windows、Linux |
| [hashbrown 0.17.2](https://crates.io/crates/hashbrown/0.17.2) | `MIT OR Apache-2.0` | GPUI |
| [hashlink 0.10.0](https://crates.io/crates/hashlink/0.10.0) | `MIT OR Apache-2.0` | Windows、Linux |
| [hdrhistogram 7.6.0](https://crates.io/crates/hdrhistogram/7.6.0) | `MIT/Apache-2.0` | Windows、Linux |
| [heck 0.5.0](https://crates.io/crates/heck/0.5.0) | `MIT OR Apache-2.0` | Windows、Linux、GPUI |
| [hex 0.4.3](https://crates.io/crates/hex/0.4.3) | `MIT OR Apache-2.0` | Windows、Linux |
| [hexf-parse 0.2.1](https://crates.io/crates/hexf-parse/0.2.1) | `CC0-1.0` | GPUI |
| [hidden-trait 0.1.2](https://crates.io/crates/hidden-trait/0.1.2) | `MIT` | GPUI |
| [home 0.5.12](https://crates.io/crates/home/0.5.12) | `MIT OR Apache-2.0` | GPUI |
| [html5ever 0.27.0](https://crates.io/crates/html5ever/0.27.0) | `MIT OR Apache-2.0` | GPUI |
| [http-body-util 0.1.5](https://crates.io/crates/http-body-util/0.1.5) | `MIT` | Windows、Linux、GPUI |
| [http-body 1.1.0](https://crates.io/crates/http-body/1.1.0) | `MIT` | Windows、Linux、GPUI |
| [http 1.5.0](https://crates.io/crates/http/1.5.0) | `MIT OR Apache-2.0` | Windows、Linux |
| [http 1.6.0](https://crates.io/crates/http/1.6.0) | `MIT OR Apache-2.0` | GPUI |
| [httparse 1.10.1](https://crates.io/crates/httparse/1.10.1) | `MIT OR Apache-2.0` | Windows、Linux、GPUI |
| [httpdate 1.0.3](https://crates.io/crates/httpdate/1.0.3) | `MIT OR Apache-2.0` | Windows、Linux |
| [hybrid-array 0.4.15](https://crates.io/crates/hybrid-array/0.4.15) | `MIT OR Apache-2.0` | GPUI |
| [hyper-rustls 0.27.10](https://crates.io/crates/hyper-rustls/0.27.10) | `Apache-2.0 OR ISC OR MIT` | Windows、Linux、GPUI |
| [hyper-util 0.1.21](https://crates.io/crates/hyper-util/0.1.21) | `MIT` | Windows、Linux、GPUI |
| [hyper 1.12.0](https://crates.io/crates/hyper/1.12.0) | `MIT` | Windows、Linux |
| [hyper 1.13.0](https://crates.io/crates/hyper/1.13.0) | `MIT` | GPUI |
| [icu_collections 2.4.0](https://crates.io/crates/icu_collections/2.4.0) | `Unicode-3.0` | Windows、Linux、GPUI |
| [icu_locale_core 2.4.0](https://crates.io/crates/icu_locale_core/2.4.0) | `Unicode-3.0` | Windows、Linux、GPUI |
| [icu_normalizer_data 2.4.0](https://crates.io/crates/icu_normalizer_data/2.4.0) | `Unicode-3.0` | Windows、Linux、GPUI |
| [icu_normalizer 2.4.0](https://crates.io/crates/icu_normalizer/2.4.0) | `Unicode-3.0` | Windows、Linux、GPUI |
| [icu_properties_data 2.4.0](https://crates.io/crates/icu_properties_data/2.4.0) | `Unicode-3.0` | Windows、Linux、GPUI |
| [icu_properties 2.4.0](https://crates.io/crates/icu_properties/2.4.0) | `Unicode-3.0` | Windows、Linux、GPUI |
| [icu_provider 2.4.0](https://crates.io/crates/icu_provider/2.4.0) | `Unicode-3.0` | Windows、Linux、GPUI |
| [idna_adapter 1.2.2](https://crates.io/crates/idna_adapter/1.2.2) | `Apache-2.0 OR MIT` | Windows、Linux、GPUI |
| [idna 1.1.0](https://crates.io/crates/idna/1.1.0) | `MIT OR Apache-2.0` | Windows、Linux、GPUI |
| [ignore 0.4.35](https://crates.io/crates/ignore/0.4.35) | `Unlicense OR MIT` | GPUI |
| [image-webp 0.2.5](https://crates.io/crates/image-webp/0.2.5) | `MIT OR Apache-2.0` | GPUI |
| [image 0.25.10](https://crates.io/crates/image/0.25.10) | `MIT OR Apache-2.0` | GPUI |
| [imagesize 0.13.0](https://crates.io/crates/imagesize/0.13.0) | `MIT` | GPUI |
| [imgref 1.12.3](https://crates.io/crates/imgref/1.12.3) | `CC0-1.0 OR Apache-2.0` | GPUI |
| [indexmap 2.14.2](https://crates.io/crates/indexmap/2.14.2) | `Apache-2.0 OR MIT` | Windows、Linux、GPUI |
| [inout 0.1.4](https://crates.io/crates/inout/0.1.4) | `MIT OR Apache-2.0` | Windows、Linux |
| [instant 0.1.13](https://crates.io/crates/instant/0.1.13) | `BSD-3-Clause` | GPUI |
| [inventory 0.3.25](https://crates.io/crates/inventory/0.3.25) | `MIT OR Apache-2.0` | GPUI |
| [ipnet 2.12.2](https://crates.io/crates/ipnet/2.12.2) | `MIT OR Apache-2.0` | Windows、Linux |
| [ipnet 2.12.3](https://crates.io/crates/ipnet/2.12.3) | `MIT OR Apache-2.0` | GPUI |
| [is_terminal_polyfill 1.70.2](https://crates.io/crates/is_terminal_polyfill/1.70.2) | `MIT OR Apache-2.0` | Windows、Linux |
| [itertools 0.11.0](https://crates.io/crates/itertools/0.11.0) | `MIT OR Apache-2.0` | GPUI |
| [itertools 0.13.0](https://crates.io/crates/itertools/0.13.0) | `MIT OR Apache-2.0` | GPUI |
| [itertools 0.14.0](https://crates.io/crates/itertools/0.14.0) | `MIT OR Apache-2.0` | GPUI |
| [itoa 1.0.18](https://crates.io/crates/itoa/1.0.18) | `MIT OR Apache-2.0` | Windows、Linux |
| [itoa 1.0.19](https://crates.io/crates/itoa/1.0.19) | `MIT OR Apache-2.0` | GPUI |
| [jobserver 0.1.35](https://crates.io/crates/jobserver/0.1.35) | `MIT OR Apache-2.0` | GPUI |
| [kurbo 0.11.3](https://crates.io/crates/kurbo/0.11.3) | `Apache-2.0 OR MIT` | GPUI |
| [kv-log-macro 1.0.7](https://crates.io/crates/kv-log-macro/1.0.7) | `MIT OR Apache-2.0` | GPUI |
| [lazy_static 1.5.1](https://crates.io/crates/lazy_static/1.5.1) | `MIT OR Apache-2.0` | Windows、Linux、GPUI |
| [lebe 0.5.3](https://crates.io/crates/lebe/0.5.3) | `BSD-3-Clause` | GPUI |
| [libc 0.2.191](https://crates.io/crates/libc/0.2.191) | `MIT OR Apache-2.0` | Windows、Linux、GPUI |
| [libloading 0.8.9](https://crates.io/crates/libloading/0.8.9) | `ISC` | GPUI |
| [libm 0.2.16](https://crates.io/crates/libm/0.2.16) | `MIT` | Windows、Linux、GPUI |
| [libsqlite3-sys 0.35.0](https://crates.io/crates/libsqlite3-sys/0.35.0) | `MIT` | Windows、Linux |
| [linux-raw-sys 0.12.1](https://crates.io/crates/linux-raw-sys/0.12.1) | `Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT` | Linux |
| [litemap 0.8.3](https://crates.io/crates/litemap/0.8.3) | `Unicode-3.0` | Windows、Linux、GPUI |
| [lock_api 0.4.14](https://crates.io/crates/lock_api/0.4.14) | `MIT OR Apache-2.0` | GPUI |
| [log 0.4.35](https://crates.io/crates/log/0.4.35) | `MIT OR Apache-2.0` | Windows、Linux、GPUI |
| [loop9 0.1.5](https://crates.io/crates/loop9/0.1.5) | `MIT` | GPUI |
| [lru-slab 0.1.3](https://crates.io/crates/lru-slab/0.1.3) | `MIT OR Apache-2.0 OR Zlib` | Windows、Linux、GPUI |
| [lsp-types 0.97.0](https://crates.io/crates/lsp-types/0.97.0) | `MIT` | GPUI |
| [lyon_algorithms 1.0.22](https://crates.io/crates/lyon_algorithms/1.0.22) | `MIT OR Apache-2.0` | GPUI |
| [lyon_geom 1.0.20](https://crates.io/crates/lyon_geom/1.0.20) | `MIT OR Apache-2.0` | GPUI |
| [lyon_path 1.0.19](https://crates.io/crates/lyon_path/1.0.19) | `MIT OR Apache-2.0` | GPUI |
| [lyon_tessellation 1.0.23](https://crates.io/crates/lyon_tessellation/1.0.23) | `MIT OR Apache-2.0` | GPUI |
| [lyon 1.0.19](https://crates.io/crates/lyon/1.0.19) | `MIT OR Apache-2.0` | GPUI |
| [lz4_flex 0.11.6](https://crates.io/crates/lz4_flex/0.11.6) | `MIT` | Windows、Linux、GPUI |
| [mac 0.1.1](https://crates.io/crates/mac/0.1.1) | `MIT/Apache-2.0` | GPUI |
| [markdown 1.0.0](https://crates.io/crates/markdown/1.0.0) | `MIT` | GPUI |
| [markup5ever_rcdom 0.3.0](https://crates.io/crates/markup5ever_rcdom/0.3.0) | `MIT OR Apache-2.0` | GPUI |
| [markup5ever 0.12.1](https://crates.io/crates/markup5ever/0.12.1) | `MIT OR Apache-2.0` | GPUI |
| [matchers 0.2.0](https://crates.io/crates/matchers/0.2.0) | `MIT` | Windows、Linux、GPUI |
| [maybe-rayon 0.1.1](https://crates.io/crates/maybe-rayon/0.1.1) | `MIT` | GPUI |
| [md-5 0.10.6](https://crates.io/crates/md-5/0.10.6) | `MIT OR Apache-2.0` | Windows、Linux、GPUI |
| [memchr 2.8.3](https://crates.io/crates/memchr/2.8.3) | `Unlicense OR MIT` | Windows、Linux、GPUI |
| [memmap2 0.9.12](https://crates.io/crates/memmap2/0.9.12) | `MIT OR Apache-2.0` | Windows、Linux、GPUI |
| [mime_guess 2.0.5](https://crates.io/crates/mime_guess/2.0.5) | `MIT` | GPUI |
| [mime 0.3.18](https://crates.io/crates/mime/0.3.18) | `MIT OR Apache-2.0` | GPUI |
| [miniz_oxide 0.8.9](https://crates.io/crates/miniz_oxide/0.8.9) | `MIT OR Zlib OR Apache-2.0` | GPUI |
| [miniz_oxide 0.9.1](https://crates.io/crates/miniz_oxide/0.9.1) | `MIT OR Zlib OR Apache-2.0` | Windows、Linux、GPUI |
| [mint 0.5.9](https://crates.io/crates/mint/0.5.9) | `MIT` | GPUI |
| [mio 1.2.4](https://crates.io/crates/mio/1.2.4) | `MIT` | Windows、Linux |
| [mio 1.2.5](https://crates.io/crates/mio/1.2.5) | `MIT` | GPUI |
| [moxcms 0.8.1](https://crates.io/crates/moxcms/0.8.1) | `BSD-3-Clause OR Apache-2.0` | GPUI |
| [multiversion_no_op 1.0.0](https://crates.io/crates/multiversion_no_op/1.0.0) | `Apache-2.0 OR MIT` | GPUI |
| [multiversion-macros 0.8.1](https://crates.io/crates/multiversion-macros/0.8.1) | `MIT OR Apache-2.0` | GPUI |
| [multiversion 0.8.1](https://crates.io/crates/multiversion/0.8.1) | `MIT OR Apache-2.0` | GPUI |
| [naga 25.0.1](https://crates.io/crates/naga/25.0.1) | `MIT OR Apache-2.0` | GPUI |
| [nanorand 0.7.0](https://crates.io/crates/nanorand/0.7.0) | `Zlib` | GPUI |
| [new_debug_unreachable 1.0.6](https://crates.io/crates/new_debug_unreachable/1.0.6) | `MIT` | GPUI |
| [no_std_io2 0.9.4](https://crates.io/crates/no_std_io2/0.9.4) | `Apache-2.0 OR MIT` | GPUI |
| [nom 8.0.0](https://crates.io/crates/nom/8.0.0) | `MIT` | Windows、Linux、GPUI |
| [noop_proc_macro 0.3.0](https://crates.io/crates/noop_proc_macro/0.3.0) | `MIT` | GPUI |
| [normpath 1.5.2](https://crates.io/crates/normpath/1.5.2) | `MIT OR Apache-2.0` | GPUI |
| [notify-types 1.0.1](https://crates.io/crates/notify-types/1.0.1) | `MIT OR Apache-2.0` | GPUI |
| [notify 7.0.0](https://crates.io/crates/notify/7.0.0) | `CC0-1.0` | GPUI |
| [ntapi 0.4.3](https://crates.io/crates/ntapi/0.4.3) | `Apache-2.0 OR MIT` | GPUI |
| [num_cpus 1.17.0](https://crates.io/crates/num_cpus/1.17.0) | `MIT OR Apache-2.0` | GPUI |
| [num-bigint-dig 0.8.6](https://crates.io/crates/num-bigint-dig/0.8.6) | `MIT/Apache-2.0` | Windows、Linux |
| [num-bigint 0.4.8](https://crates.io/crates/num-bigint/0.4.8) | `MIT OR Apache-2.0` | GPUI |
| [num-derive 0.4.2](https://crates.io/crates/num-derive/0.4.2) | `MIT OR Apache-2.0` | GPUI |
| [num-integer 0.1.47](https://crates.io/crates/num-integer/0.1.47) | `MIT OR Apache-2.0` | Windows、Linux、GPUI |
| [num-iter 0.1.46](https://crates.io/crates/num-iter/0.1.46) | `MIT OR Apache-2.0` | Windows、Linux |
| [num-rational 0.4.2](https://crates.io/crates/num-rational/0.4.2) | `MIT OR Apache-2.0` | GPUI |
| [num-traits 0.2.19](https://crates.io/crates/num-traits/0.2.19) | `MIT OR Apache-2.0` | Windows、Linux、GPUI |
| [object 0.39.1](https://crates.io/crates/object/0.39.1) | `Apache-2.0 OR MIT` | GPUI |
| [once_cell_polyfill 1.70.2](https://crates.io/crates/once_cell_polyfill/1.70.2) | `MIT OR Apache-2.0` | Windows |
| [once_cell 1.21.4](https://crates.io/crates/once_cell/1.21.4) | `MIT OR Apache-2.0` | Windows、Linux、GPUI |
| [parking_lot_core 0.9.12](https://crates.io/crates/parking_lot_core/0.9.12) | `MIT OR Apache-2.0` | GPUI |
| [parking_lot 0.12.5](https://crates.io/crates/parking_lot/0.12.5) | `MIT OR Apache-2.0` | GPUI |
| [parking 2.2.1](https://crates.io/crates/parking/2.2.1) | `Apache-2.0 OR MIT` | GPUI |
| [paste 1.0.15](https://crates.io/crates/paste/1.0.15) | `MIT OR Apache-2.0` | GPUI |
| [pastey 0.1.1](https://crates.io/crates/pastey/0.1.1) | `MIT OR Apache-2.0` | GPUI |
| [pem-rfc7468 0.7.0](https://crates.io/crates/pem-rfc7468/0.7.0) | `Apache-2.0 OR MIT` | Windows、Linux |
| [percent-encoding 2.3.2](https://crates.io/crates/percent-encoding/2.3.2) | `MIT OR Apache-2.0` | Windows、Linux、GPUI |
| [phf_codegen 0.11.3](https://crates.io/crates/phf_codegen/0.11.3) | `MIT` | GPUI |
| [phf_generator 0.11.3](https://crates.io/crates/phf_generator/0.11.3) | `MIT` | GPUI |
| [phf_shared 0.11.3](https://crates.io/crates/phf_shared/0.11.3) | `MIT` | GPUI |
| [phf 0.11.3](https://crates.io/crates/phf/0.11.3) | `MIT` | GPUI |
| [pico-args 0.5.0](https://crates.io/crates/pico-args/0.5.0) | `MIT` | GPUI |
| [pin-project-internal 1.2.0](https://crates.io/crates/pin-project-internal/1.2.0) | `Apache-2.0 OR MIT` | GPUI |
| [pin-project-lite 0.2.17](https://crates.io/crates/pin-project-lite/0.2.17) | `Apache-2.0 OR MIT` | Windows、Linux |
| [pin-project-lite 0.2.19](https://crates.io/crates/pin-project-lite/0.2.19) | `Apache-2.0 OR MIT` | GPUI |
| [pin-project 1.2.0](https://crates.io/crates/pin-project/1.2.0) | `Apache-2.0 OR MIT` | GPUI |
| [pin-utils 0.1.1](https://crates.io/crates/pin-utils/0.1.1) | `MIT OR Apache-2.0` | GPUI |
| [piper 0.2.5](https://crates.io/crates/piper/0.2.5) | `MIT OR Apache-2.0` | GPUI |
| [pkcs1 0.7.5](https://crates.io/crates/pkcs1/0.7.5) | `Apache-2.0 OR MIT` | Windows、Linux |
| [pkcs8 0.10.2](https://crates.io/crates/pkcs8/0.10.2) | `Apache-2.0 OR MIT` | Windows、Linux |
| [pkg-config 0.3.34](https://crates.io/crates/pkg-config/0.3.34) | `MIT OR Apache-2.0` | Windows、Linux |
| [png 0.17.16](https://crates.io/crates/png/0.17.16) | `MIT OR Apache-2.0` | GPUI |
| [png 0.18.1](https://crates.io/crates/png/0.18.1) | `MIT OR Apache-2.0` | GPUI |
| [polling 3.11.0](https://crates.io/crates/polling/3.11.0) | `Apache-2.0 OR MIT` | GPUI |
| [pollster 0.2.5](https://crates.io/crates/pollster/0.2.5) | `Apache-2.0/MIT` | GPUI |
| [postage 0.5.0](https://crates.io/crates/postage/0.5.0) | `MIT` | GPUI |
| [potential_utf 0.1.6](https://crates.io/crates/potential_utf/0.1.6) | `Unicode-3.0` | Windows、Linux、GPUI |
| [ppv-lite86 0.2.21](https://crates.io/crates/ppv-lite86/0.2.21) | `MIT OR Apache-2.0` | Windows、Linux、GPUI |
| [precomputed-hash 0.1.1](https://crates.io/crates/precomputed-hash/0.1.1) | `MIT` | GPUI |
| [proc-macro-error-attr2 2.0.0](https://crates.io/crates/proc-macro-error-attr2/2.0.0) | `MIT OR Apache-2.0` | GPUI |
| [proc-macro-error2 2.0.1](https://crates.io/crates/proc-macro-error2/2.0.1) | `MIT OR Apache-2.0` | GPUI |
| [proc-macro2 1.0.107](https://crates.io/crates/proc-macro2/1.0.107) | `MIT OR Apache-2.0` | Windows、Linux、GPUI |
| [profiling-procmacros 1.0.18](https://crates.io/crates/profiling-procmacros/1.0.18) | `MIT OR Apache-2.0` | GPUI |
| [profiling 1.0.18](https://crates.io/crates/profiling/1.0.18) | `MIT OR Apache-2.0` | GPUI |
| [psm 0.1.32](https://crates.io/crates/psm/0.1.32) | `MIT OR Apache-2.0` | GPUI |
| [pxfm 0.1.30](https://crates.io/crates/pxfm/0.1.30) | `BSD-3-Clause OR Apache-2.0` | GPUI |
| [qoi 0.4.1](https://crates.io/crates/qoi/0.4.1) | `MIT/Apache-2.0` | GPUI |
| [quick-error 2.0.1](https://crates.io/crates/quick-error/2.0.1) | `MIT/Apache-2.0` | GPUI |
| [quinn-proto 0.11.19](https://crates.io/crates/quinn-proto/0.11.19) | `MIT OR Apache-2.0` | Windows、Linux、GPUI |
| [quinn-udp 0.5.16](https://crates.io/crates/quinn-udp/0.5.16) | `MIT OR Apache-2.0` | Windows、Linux、GPUI |
| [quinn 0.11.12](https://crates.io/crates/quinn/0.11.12) | `MIT OR Apache-2.0` | Windows、Linux、GPUI |
| [quote 1.0.47](https://crates.io/crates/quote/1.0.47) | `MIT OR Apache-2.0` | Windows、Linux、GPUI |
| [rand_chacha 0.3.1](https://crates.io/crates/rand_chacha/0.3.1) | `MIT OR Apache-2.0` | Windows、Linux、GPUI |
| [rand_chacha 0.9.0](https://crates.io/crates/rand_chacha/0.9.0) | `MIT OR Apache-2.0` | GPUI |
| [rand_core 0.10.1](https://crates.io/crates/rand_core/0.10.1) | `MIT OR Apache-2.0` | Windows、Linux、GPUI |
| [rand_core 0.6.4](https://crates.io/crates/rand_core/0.6.4) | `MIT OR Apache-2.0` | Windows、Linux、GPUI |
| [rand_core 0.9.5](https://crates.io/crates/rand_core/0.9.5) | `MIT OR Apache-2.0` | GPUI |
| [rand_pcg 0.10.2](https://crates.io/crates/rand_pcg/0.10.2) | `MIT OR Apache-2.0` | Windows、Linux |
| [rand_pcg 0.10.3](https://crates.io/crates/rand_pcg/0.10.3) | `MIT OR Apache-2.0` | GPUI |
| [rand 0.10.4](https://crates.io/crates/rand/0.10.4) | `MIT OR Apache-2.0` | Windows、Linux、GPUI |
| [rand 0.8.8](https://crates.io/crates/rand/0.8.8) | `MIT OR Apache-2.0` | Windows、Linux、GPUI |
| [rand 0.9.5](https://crates.io/crates/rand/0.9.5) | `MIT OR Apache-2.0` | GPUI |
| [rav1e 0.8.1](https://crates.io/crates/rav1e/0.8.1) | `BSD-2-Clause` | GPUI |
| [ravif 0.13.0](https://crates.io/crates/ravif/0.13.0) | `BSD-3-Clause` | GPUI |
| [raw-window-handle 0.6.2](https://crates.io/crates/raw-window-handle/0.6.2) | `MIT OR Apache-2.0 OR Zlib` | GPUI |
| [rayon-core 1.13.0](https://crates.io/crates/rayon-core/1.13.0) | `MIT OR Apache-2.0` | GPUI |
| [rayon 1.12.0](https://crates.io/crates/rayon/1.12.0) | `MIT OR Apache-2.0` | GPUI |
| [redb 4.5.0](https://crates.io/crates/redb/4.5.0) | `MIT OR Apache-2.0` | Windows、Linux、GPUI |
| [ref-cast-impl 1.0.27](https://crates.io/crates/ref-cast-impl/1.0.27) | `MIT OR Apache-2.0` | Windows、Linux、GPUI |
| [ref-cast 1.0.27](https://crates.io/crates/ref-cast/1.0.27) | `MIT OR Apache-2.0` | Windows、Linux、GPUI |
| [regex-automata 0.4.18](https://crates.io/crates/regex-automata/0.4.18) | `MIT OR Apache-2.0` | Windows、Linux |
| [regex-automata 0.4.19](https://crates.io/crates/regex-automata/0.4.19) | `MIT OR Apache-2.0` | GPUI |
| [regex-syntax 0.8.11](https://crates.io/crates/regex-syntax/0.8.11) | `MIT OR Apache-2.0` | Windows、Linux |
| [regex-syntax 0.8.12](https://crates.io/crates/regex-syntax/0.8.12) | `MIT OR Apache-2.0` | GPUI |
| [regex 1.13.2](https://crates.io/crates/regex/1.13.2) | `MIT OR Apache-2.0` | GPUI |
| [reqwest 0.12.28](https://crates.io/crates/reqwest/0.12.28) | `MIT OR Apache-2.0` | Windows、Linux、GPUI |
| [resvg 0.45.1](https://crates.io/crates/resvg/0.45.1) | `Apache-2.0 OR MIT` | GPUI |
| [rgb 0.8.53](https://crates.io/crates/rgb/0.8.53) | `MIT` | GPUI |
| [ring 0.17.14](https://crates.io/crates/ring/0.17.14) | `Apache-2.0 AND ISC` | Windows、Linux、GPUI |
| [ropey 2.0.0-beta.1](https://crates.io/crates/ropey/2.0.0-beta.1) | `MIT OR Apache-2.0` | GPUI |
| [roxmltree 0.20.0](https://crates.io/crates/roxmltree/0.20.0) | `MIT OR Apache-2.0` | GPUI |
| [rsa 0.9.10](https://crates.io/crates/rsa/0.9.10) | `MIT OR Apache-2.0` | Windows、Linux |
| [rusqlite 0.37.0](https://crates.io/crates/rusqlite/0.37.0) | `MIT` | Windows、Linux |
| [rust-embed-impl 8.14.0](https://crates.io/crates/rust-embed-impl/8.14.0) | `MIT` | GPUI |
| [rust-embed-utils 8.14.0](https://crates.io/crates/rust-embed-utils/8.14.0) | `MIT` | GPUI |
| [rust-embed 8.14.0](https://crates.io/crates/rust-embed/8.14.0) | `MIT` | GPUI |
| [rust-i18n-macro 3.1.5](https://crates.io/crates/rust-i18n-macro/3.1.5) | `MIT` | GPUI |
| [rust-i18n-support 3.1.5](https://crates.io/crates/rust-i18n-support/3.1.5) | `MIT` | GPUI |
| [rust-i18n 3.1.5](https://crates.io/crates/rust-i18n/3.1.5) | `MIT` | GPUI |
| [rustc_version 0.4.1](https://crates.io/crates/rustc_version/0.4.1) | `MIT OR Apache-2.0` | GPUI |
| [rustc-hash 1.1.0](https://crates.io/crates/rustc-hash/1.1.0) | `Apache-2.0/MIT` | GPUI |
| [rustc-hash 2.1.3](https://crates.io/crates/rustc-hash/2.1.3) | `Apache-2.0 OR MIT` | Windows、Linux、GPUI |
| [rustix 1.1.6](https://crates.io/crates/rustix/1.1.6) | `Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT` | Linux、GPUI |
| [rustls-native-certs 0.8.5](https://crates.io/crates/rustls-native-certs/0.8.5) | `Apache-2.0 OR ISC OR MIT` | GPUI |
| [rustls-pemfile 2.2.0](https://crates.io/crates/rustls-pemfile/2.2.0) | `Apache-2.0 OR ISC OR MIT` | GPUI |
| [rustls-pki-types 1.16.0](https://crates.io/crates/rustls-pki-types/1.16.0) | `MIT OR Apache-2.0` | Windows、Linux、GPUI |
| [rustls-webpki 0.103.17](https://crates.io/crates/rustls-webpki/0.103.17) | `ISC` | Windows、Linux、GPUI |
| [rustls 0.23.46](https://crates.io/crates/rustls/0.23.46) | `Apache-2.0 OR ISC OR MIT` | Windows、Linux |
| [rustls 0.23.47](https://crates.io/crates/rustls/0.23.47) | `Apache-2.0 OR ISC OR MIT` | GPUI |
| [rustversion 1.0.23](https://crates.io/crates/rustversion/1.0.23) | `MIT OR Apache-2.0` | GPUI |
| [rustybuzz 0.20.1](https://crates.io/crates/rustybuzz/0.20.1) | `MIT` | GPUI |
| [ryu 1.0.23](https://crates.io/crates/ryu/1.0.23) | `Apache-2.0 OR BSL-1.0` | Windows、Linux、GPUI |
| [same-file 1.0.6](https://crates.io/crates/same-file/1.0.6) | `Unlicense/MIT` | GPUI |
| [schannel 0.1.30](https://crates.io/crates/schannel/0.1.30) | `MIT` | GPUI |
| [schemars_derive 1.2.3](https://crates.io/crates/schemars_derive/1.2.3) | `MIT` | GPUI |
| [schemars 1.2.3](https://crates.io/crates/schemars/1.2.3) | `MIT` | GPUI |
| [scopeguard 1.2.0](https://crates.io/crates/scopeguard/1.2.0) | `MIT OR Apache-2.0` | GPUI |
| [seahash 4.1.0](https://crates.io/crates/seahash/4.1.0) | `MIT` | GPUI |
| [semver 1.0.28](https://crates.io/crates/semver/1.0.28) | `MIT OR Apache-2.0` | GPUI |
| [serde_core 1.0.229](https://crates.io/crates/serde_core/1.0.229) | `MIT OR Apache-2.0` | Windows、Linux、GPUI |
| [serde_derive_internals 0.30.0](https://crates.io/crates/serde_derive_internals/0.30.0) | `MIT OR Apache-2.0` | GPUI |
| [serde_derive 1.0.229](https://crates.io/crates/serde_derive/1.0.229) | `MIT OR Apache-2.0` | Windows、Linux、GPUI |
| [serde_fmt 1.1.0](https://crates.io/crates/serde_fmt/1.1.0) | `Apache-2.0 OR MIT` | GPUI |
| [serde_json_lenient 0.2.4](https://crates.io/crates/serde_json_lenient/0.2.4) | `MIT/Apache-2.0` | GPUI |
| [serde_json 1.0.154](https://crates.io/crates/serde_json/1.0.154) | `MIT OR Apache-2.0` | Windows、Linux、GPUI |
| [serde_repr 0.1.21](https://crates.io/crates/serde_repr/0.1.21) | `MIT OR Apache-2.0` | GPUI |
| [serde_spanned 0.6.9](https://crates.io/crates/serde_spanned/0.6.9) | `MIT OR Apache-2.0` | Windows、Linux、GPUI |
| [serde_spanned 1.1.3](https://crates.io/crates/serde_spanned/1.1.3) | `MIT OR Apache-2.0` | GPUI |
| [serde_urlencoded 0.7.1](https://crates.io/crates/serde_urlencoded/0.7.1) | `MIT/Apache-2.0` | Windows、Linux、GPUI |
| [serde_yaml 0.9.34+deprecated](https://crates.io/crates/serde_yaml/0.9.34+deprecated) | `MIT OR Apache-2.0` | GPUI |
| [serde 1.0.229](https://crates.io/crates/serde/1.0.229) | `MIT OR Apache-2.0` | Windows、Linux、GPUI |
| [sha1_smol 1.0.1](https://crates.io/crates/sha1_smol/1.0.1) | `BSD-3-Clause` | GPUI |
| [sha1 0.10.7](https://crates.io/crates/sha1/0.10.7) | `MIT OR Apache-2.0` | Windows、Linux |
| [sha2 0.10.9](https://crates.io/crates/sha2/0.10.9) | `MIT OR Apache-2.0` | Windows、Linux、GPUI |
| [sha2 0.11.3](https://crates.io/crates/sha2/0.11.3) | `MIT OR Apache-2.0` | GPUI |
| [sharded-slab 0.1.7](https://crates.io/crates/sharded-slab/0.1.7) | `MIT` | Windows、Linux、GPUI |
| [shlex 1.3.0](https://crates.io/crates/shlex/1.3.0) | `MIT OR Apache-2.0` | GPUI |
| [shlex 2.0.1](https://crates.io/crates/shlex/2.0.1) | `MIT OR Apache-2.0` | Windows、Linux、GPUI |
| [signal-hook-registry 1.4.8](https://crates.io/crates/signal-hook-registry/1.4.8) | `MIT OR Apache-2.0` | Linux |
| [signature 2.2.0](https://crates.io/crates/signature/2.2.0) | `Apache-2.0 OR MIT` | Windows、Linux |
| [simd_helpers 0.1.1](https://crates.io/crates/simd_helpers/0.1.1) | `MIT` | GPUI |
| [simd-adler32 0.3.10](https://crates.io/crates/simd-adler32/0.3.10) | `MIT` | Windows、Linux、GPUI |
| [simd-json 0.14.3](https://crates.io/crates/simd-json/0.14.3) | `Apache-2.0 OR MIT` | Windows、Linux、GPUI |
| [simdutf8 0.1.5](https://crates.io/crates/simdutf8/0.1.5) | `MIT OR Apache-2.0` | Windows、Linux、GPUI |
| [simplecss 0.2.2](https://crates.io/crates/simplecss/0.2.2) | `Apache-2.0 OR MIT` | GPUI |
| [siphasher 1.0.4](https://crates.io/crates/siphasher/1.0.4) | `MIT OR Apache-2.0` | GPUI |
| [slab 0.4.12](https://crates.io/crates/slab/0.4.12) | `MIT` | Windows、Linux、GPUI |
| [slotmap 1.1.1](https://crates.io/crates/slotmap/1.1.1) | `Zlib` | GPUI |
| [smallvec 1.16.4](https://crates.io/crates/smallvec/1.16.4) | `MIT OR Apache-2.0` | Windows、Linux |
| [smallvec 1.16.6](https://crates.io/crates/smallvec/1.16.6) | `MIT OR Apache-2.0` | GPUI |
| [smol 2.0.2](https://crates.io/crates/smol/2.0.2) | `Apache-2.0 OR MIT` | GPUI |
| [socket2 0.6.5](https://crates.io/crates/socket2/0.6.5) | `MIT OR Apache-2.0` | Windows、Linux、GPUI |
| [spin 0.9.9](https://crates.io/crates/spin/0.9.9) | `MIT` | Windows、Linux、GPUI |
| [spirv 0.3.0+sdk-1.3.268.0](https://crates.io/crates/spirv/0.3.0+sdk-1.3.268.0) | `Apache-2.0` | GPUI |
| [spki 0.7.3](https://crates.io/crates/spki/0.7.3) | `Apache-2.0 OR MIT` | Windows、Linux |
| [stable_deref_trait 1.2.1](https://crates.io/crates/stable_deref_trait/1.2.1) | `MIT OR Apache-2.0` | Windows、Linux、GPUI |
| [stacker 0.1.25](https://crates.io/crates/stacker/0.1.25) | `MIT OR Apache-2.0` | GPUI |
| [stacksafe-macro 0.1.4](https://crates.io/crates/stacksafe-macro/0.1.4) | `Apache-2.0` | GPUI |
| [stacksafe 0.1.4](https://crates.io/crates/stacksafe/0.1.4) | `Apache-2.0` | GPUI |
| [static_assertions 1.1.0](https://crates.io/crates/static_assertions/1.1.0) | `MIT OR Apache-2.0` | GPUI |
| [str_indices 0.4.4](https://crates.io/crates/str_indices/0.4.4) | `MIT OR Apache-2.0` | GPUI |
| [streaming-iterator 0.1.9](https://crates.io/crates/streaming-iterator/0.1.9) | `MIT OR Apache-2.0` | GPUI |
| [strict-num 0.1.1](https://crates.io/crates/strict-num/0.1.1) | `MIT` | GPUI |
| [string_cache_codegen 0.5.4](https://crates.io/crates/string_cache_codegen/0.5.4) | `MIT OR Apache-2.0` | GPUI |
| [string_cache 0.8.9](https://crates.io/crates/string_cache/0.8.9) | `MIT OR Apache-2.0` | GPUI |
| [strsim 0.11.1](https://crates.io/crates/strsim/0.11.1) | `MIT` | Windows、Linux |
| [strum_macros 0.26.4](https://crates.io/crates/strum_macros/0.26.4) | `MIT` | GPUI |
| [strum_macros 0.27.2](https://crates.io/crates/strum_macros/0.27.2) | `MIT` | GPUI |
| [strum 0.26.3](https://crates.io/crates/strum/0.26.3) | `MIT` | GPUI |
| [strum 0.27.2](https://crates.io/crates/strum/0.27.2) | `MIT` | GPUI |
| [subtle 2.6.1](https://crates.io/crates/subtle/2.6.1) | `BSD-3-Clause` | Windows、Linux、GPUI |
| [sval_buffer 2.22.0](https://crates.io/crates/sval_buffer/2.22.0) | `Apache-2.0 OR MIT` | GPUI |
| [sval_dynamic 2.22.0](https://crates.io/crates/sval_dynamic/2.22.0) | `Apache-2.0 OR MIT` | GPUI |
| [sval_fmt 2.22.0](https://crates.io/crates/sval_fmt/2.22.0) | `Apache-2.0 OR MIT` | GPUI |
| [sval_json 2.22.0](https://crates.io/crates/sval_json/2.22.0) | `Apache-2.0 OR MIT` | GPUI |
| [sval_nested 2.22.0](https://crates.io/crates/sval_nested/2.22.0) | `Apache-2.0 OR MIT` | GPUI |
| [sval_ref 2.22.0](https://crates.io/crates/sval_ref/2.22.0) | `Apache-2.0 OR MIT` | GPUI |
| [sval_serde 2.22.0](https://crates.io/crates/sval_serde/2.22.0) | `Apache-2.0 OR MIT` | GPUI |
| [sval 2.22.0](https://crates.io/crates/sval/2.22.0) | `Apache-2.0 OR MIT` | GPUI |
| [svg_fmt 0.4.5](https://crates.io/crates/svg_fmt/0.4.5) | `MIT/Apache-2.0` | GPUI |
| [svgtypes 0.15.3](https://crates.io/crates/svgtypes/0.15.3) | `Apache-2.0 OR MIT` | GPUI |
| [syn 1.0.109](https://crates.io/crates/syn/1.0.109) | `MIT OR Apache-2.0` | GPUI |
| [syn 2.0.119](https://crates.io/crates/syn/2.0.119) | `MIT OR Apache-2.0` | Windows、Linux、GPUI |
| [syn 3.0.10](https://crates.io/crates/syn/3.0.10) | `MIT OR Apache-2.0` | GPUI |
| [syn 3.0.9](https://crates.io/crates/syn/3.0.9) | `MIT OR Apache-2.0` | Windows、Linux |
| [sync_wrapper 1.0.2](https://crates.io/crates/sync_wrapper/1.0.2) | `Apache-2.0` | Windows、Linux、GPUI |
| [synstructure 0.14.0](https://crates.io/crates/synstructure/0.14.0) | `MIT` | Windows、Linux、GPUI |
| [sysinfo 0.31.4](https://crates.io/crates/sysinfo/0.31.4) | `MIT` | GPUI |
| [taffy 0.9.0](https://crates.io/crates/taffy/0.9.0) | `MIT` | GPUI |
| [take-until 0.2.0](https://crates.io/crates/take-until/0.2.0) | `MIT` | GPUI |
| [target-features 0.1.6](https://crates.io/crates/target-features/0.1.6) | `MIT OR Apache-2.0` | GPUI |
| [tempfile 3.27.0](https://crates.io/crates/tempfile/3.27.0) | `MIT OR Apache-2.0` | Windows、Linux、GPUI |
| [tendril 0.4.3](https://crates.io/crates/tendril/0.4.3) | `MIT/Apache-2.0` | GPUI |
| [termcolor 1.4.1](https://crates.io/crates/termcolor/1.4.1) | `Unlicense OR MIT` | GPUI |
| [thiserror-impl 1.0.69](https://crates.io/crates/thiserror-impl/1.0.69) | `MIT OR Apache-2.0` | Windows、Linux、GPUI |
| [thiserror-impl 2.0.21](https://crates.io/crates/thiserror-impl/2.0.21) | `MIT OR Apache-2.0` | Windows、Linux、GPUI |
| [thiserror 1.0.69](https://crates.io/crates/thiserror/1.0.69) | `MIT OR Apache-2.0` | Windows、Linux、GPUI |
| [thiserror 2.0.21](https://crates.io/crates/thiserror/2.0.21) | `MIT OR Apache-2.0` | Windows、Linux、GPUI |
| [thread_local 1.1.10](https://crates.io/crates/thread_local/1.1.10) | `MIT OR Apache-2.0` | Windows、Linux、GPUI |
| [tiff 0.11.3](https://crates.io/crates/tiff/0.11.3) | `MIT` | GPUI |
| [tiny-keccak 2.0.2](https://crates.io/crates/tiny-keccak/2.0.2) | `CC0-1.0` | GPUI |
| [tiny-skia-path 0.11.4](https://crates.io/crates/tiny-skia-path/0.11.4) | `BSD-3-Clause` | GPUI |
| [tiny-skia 0.11.4](https://crates.io/crates/tiny-skia/0.11.4) | `BSD-3-Clause` | GPUI |
| [tinystr 0.8.5](https://crates.io/crates/tinystr/0.8.5) | `Unicode-3.0` | Windows、Linux、GPUI |
| [tinyvec 1.13.3](https://crates.io/crates/tinyvec/1.13.3) | `Zlib OR Apache-2.0 OR MIT` | Windows、Linux、GPUI |
| [tls_codec_derive 0.4.2](https://crates.io/crates/tls_codec_derive/0.4.2) | `Apache-2.0 OR MIT` | Windows、Linux |
| [tls_codec 0.4.2](https://crates.io/crates/tls_codec/0.4.2) | `Apache-2.0 OR MIT` | Windows、Linux |
| [tokio-macros 2.7.2](https://crates.io/crates/tokio-macros/2.7.2) | `MIT` | Windows、Linux |
| [tokio-rustls 0.26.6](https://crates.io/crates/tokio-rustls/0.26.6) | `MIT OR Apache-2.0` | Windows、Linux、GPUI |
| [tokio-socks 0.5.3](https://crates.io/crates/tokio-socks/0.5.3) | `MIT` | GPUI |
| [tokio-util 0.7.20](https://crates.io/crates/tokio-util/0.7.20) | `MIT` | Windows、Linux、GPUI |
| [tokio 1.54.1](https://crates.io/crates/tokio/1.54.1) | `MIT` | Windows、Linux、GPUI |
| [toml_datetime 0.6.11](https://crates.io/crates/toml_datetime/0.6.11) | `MIT OR Apache-2.0` | Windows、Linux、GPUI |
| [toml_datetime 1.1.3+spec-1.1.0](https://crates.io/crates/toml_datetime/1.1.3+spec-1.1.0) | `MIT OR Apache-2.0` | GPUI |
| [toml_edit 0.22.27](https://crates.io/crates/toml_edit/0.22.27) | `MIT OR Apache-2.0` | Windows、Linux、GPUI |
| [toml_parser 1.1.7+spec-1.1.0](https://crates.io/crates/toml_parser/1.1.7+spec-1.1.0) | `MIT OR Apache-2.0` | GPUI |
| [toml_write 0.1.2](https://crates.io/crates/toml_write/0.1.2) | `MIT OR Apache-2.0` | Windows、Linux、GPUI |
| [toml_writer 1.2.0+spec-1.1.0](https://crates.io/crates/toml_writer/1.2.0+spec-1.1.0) | `MIT OR Apache-2.0` | GPUI |
| [toml 0.8.23](https://crates.io/crates/toml/0.8.23) | `MIT OR Apache-2.0` | Windows、Linux、GPUI |
| [toml 1.2.3+spec-1.1.0](https://crates.io/crates/toml/1.2.3+spec-1.1.0) | `MIT OR Apache-2.0` | GPUI |
| [tower-http 0.6.11](https://crates.io/crates/tower-http/0.6.11) | `MIT` | Windows、Linux、GPUI |
| [tower-layer 0.3.3](https://crates.io/crates/tower-layer/0.3.3) | `MIT` | Windows、Linux、GPUI |
| [tower-service 0.3.3](https://crates.io/crates/tower-service/0.3.3) | `MIT` | Windows、Linux、GPUI |
| [tower 0.5.3](https://crates.io/crates/tower/0.5.3) | `MIT` | Windows、Linux、GPUI |
| [tracing-attributes 0.1.31](https://crates.io/crates/tracing-attributes/0.1.31) | `MIT` | Windows、Linux、GPUI |
| [tracing-core 0.1.36](https://crates.io/crates/tracing-core/0.1.36) | `MIT` | Windows、Linux、GPUI |
| [tracing-log 0.2.0](https://crates.io/crates/tracing-log/0.2.0) | `MIT` | Windows、Linux、GPUI |
| [tracing-subscriber 0.3.23](https://crates.io/crates/tracing-subscriber/0.3.23) | `MIT` | Windows、Linux、GPUI |
| [tracing 0.1.44](https://crates.io/crates/tracing/0.1.44) | `MIT` | Windows、Linux、GPUI |
| [tree-sitter-json 0.24.8](https://crates.io/crates/tree-sitter-json/0.24.8) | `MIT` | GPUI |
| [tree-sitter-language 0.1.9](https://crates.io/crates/tree-sitter-language/0.1.9) | `MIT` | GPUI |
| [tree-sitter 0.25.10](https://crates.io/crates/tree-sitter/0.25.10) | `MIT` | GPUI |
| [triomphe 0.1.17](https://crates.io/crates/triomphe/0.1.17) | `MIT OR Apache-2.0` | GPUI |
| [try-lock 0.2.5](https://crates.io/crates/try-lock/0.2.5) | `MIT` | Windows、Linux、GPUI |
| [ttf-parser 0.25.1](https://crates.io/crates/ttf-parser/0.25.1) | `MIT OR Apache-2.0` | GPUI |
| [twox-hash 2.1.5](https://crates.io/crates/twox-hash/2.1.5) | `MIT` | Windows、Linux、GPUI |
| [typeid 1.0.3](https://crates.io/crates/typeid/1.0.3) | `MIT OR Apache-2.0` | GPUI |
| [typenum 1.20.1](https://crates.io/crates/typenum/1.20.1) | `MIT OR Apache-2.0` | Windows、Linux、GPUI |
| [unicase 2.10.0](https://crates.io/crates/unicase/2.10.0) | `MIT OR Apache-2.0` | GPUI |
| [unicode-bidi-mirroring 0.4.0](https://crates.io/crates/unicode-bidi-mirroring/0.4.0) | `MIT/Apache-2.0` | GPUI |
| [unicode-bidi 0.3.18](https://crates.io/crates/unicode-bidi/0.3.18) | `MIT OR Apache-2.0` | GPUI |
| [unicode-ccc 0.4.0](https://crates.io/crates/unicode-ccc/0.4.0) | `MIT/Apache-2.0` | GPUI |
| [unicode-id 0.3.7](https://crates.io/crates/unicode-id/0.3.7) | `MIT OR Apache-2.0` | GPUI |
| [unicode-ident 1.0.27](https://crates.io/crates/unicode-ident/1.0.27) | `(MIT OR Apache-2.0) AND Unicode-3.0` | Windows、Linux、GPUI |
| [unicode-properties 0.1.5](https://crates.io/crates/unicode-properties/0.1.5) | `(MIT OR Apache-2.0) AND Unicode-3.0` | GPUI |
| [unicode-script 0.5.9](https://crates.io/crates/unicode-script/0.5.9) | `MIT OR Apache-2.0` | GPUI |
| [unicode-segmentation 1.13.3](https://crates.io/crates/unicode-segmentation/1.13.3) | `MIT OR Apache-2.0` | GPUI |
| [unicode-vo 0.1.0](https://crates.io/crates/unicode-vo/0.1.0) | `MIT/Apache-2.0` | GPUI |
| [unicode-width 0.2.3](https://crates.io/crates/unicode-width/0.2.3) | `MIT OR Apache-2.0` | GPUI |
| [unsafe-libyaml 0.2.11](https://crates.io/crates/unsafe-libyaml/0.2.11) | `MIT` | GPUI |
| [untrusted 0.9.0](https://crates.io/crates/untrusted/0.9.0) | `ISC` | Windows、Linux、GPUI |
| [url 2.5.8](https://crates.io/crates/url/2.5.8) | `MIT OR Apache-2.0` | Windows、Linux |
| [url 2.5.9](https://crates.io/crates/url/2.5.9) | `MIT OR Apache-2.0` | GPUI |
| [usvg 0.45.1](https://crates.io/crates/usvg/0.45.1) | `Apache-2.0 OR MIT` | GPUI |
| [utf_types 1.0.0](https://crates.io/crates/utf_types/1.0.0) | `Apache-2.0 OR MIT` | Windows、Linux、GPUI |
| [utf-8 0.7.6](https://crates.io/crates/utf-8/0.7.6) | `MIT OR Apache-2.0` | GPUI |
| [utf8_iter 1.1.0](https://crates.io/crates/utf8_iter/1.1.0) | `Apache-2.0 OR MIT` | Windows、Linux、GPUI |
| [utf8parse 0.2.2](https://crates.io/crates/utf8parse/0.2.2) | `Apache-2.0 OR MIT` | Windows、Linux |
| [uuid 1.29.3](https://crates.io/crates/uuid/1.29.3) | `Apache-2.0 OR MIT` | GPUI |
| [v_frame 0.3.9](https://crates.io/crates/v_frame/0.3.9) | `BSD-2-Clause` | GPUI |
| [value-bag-serde1 1.14.1](https://crates.io/crates/value-bag-serde1/1.14.1) | `Apache-2.0 OR MIT` | GPUI |
| [value-bag-sval2 1.14.1](https://crates.io/crates/value-bag-sval2/1.14.1) | `Apache-2.0 OR MIT` | GPUI |
| [value-bag 1.14.1](https://crates.io/crates/value-bag/1.14.1) | `Apache-2.0 OR MIT` | GPUI |
| [value-trait 0.10.1](https://crates.io/crates/value-trait/0.10.1) | `Apache-2.0/MIT` | Windows、Linux、GPUI |
| [vcpkg 0.2.15](https://crates.io/crates/vcpkg/0.2.15) | `MIT/Apache-2.0` | Windows、Linux |
| [version_check 0.9.5](https://crates.io/crates/version_check/0.9.5) | `MIT/Apache-2.0` | Windows、Linux、GPUI |
| [vswhom-sys 0.1.3](https://crates.io/crates/vswhom-sys/0.1.3) | `MIT` | GPUI |
| [vswhom 0.1.0](https://crates.io/crates/vswhom/0.1.0) | `MIT` | GPUI |
| [waker-fn 1.2.0](https://crates.io/crates/waker-fn/1.2.0) | `Apache-2.0 OR MIT` | GPUI |
| [walkdir 2.5.1](https://crates.io/crates/walkdir/2.5.1) | `Unlicense/MIT` | GPUI |
| [want 0.3.2](https://crates.io/crates/want/0.3.2) | `MIT` | Windows、Linux、GPUI |
| [wasm-bindgen-macro-support 0.2.130](https://crates.io/crates/wasm-bindgen-macro-support/0.2.130) | `MIT OR Apache-2.0` | GPUI |
| [wasm-bindgen-macro 0.2.130](https://crates.io/crates/wasm-bindgen-macro/0.2.130) | `MIT OR Apache-2.0` | GPUI |
| [wasm-bindgen-shared 0.2.130](https://crates.io/crates/wasm-bindgen-shared/0.2.130) | `MIT OR Apache-2.0` | GPUI |
| [wasm-bindgen 0.2.130](https://crates.io/crates/wasm-bindgen/0.2.130) | `MIT OR Apache-2.0` | GPUI |
| [webpki-roots 1.0.12](https://crates.io/crates/webpki-roots/1.0.12) | `CDLA-Permissive-2.0` | Windows、Linux |
| [weezl 0.1.12](https://crates.io/crates/weezl/0.1.12) | `MIT OR Apache-2.0` | GPUI |
| [which 6.0.3](https://crates.io/crates/which/6.0.3) | `MIT` | GPUI |
| [winapi-util 0.1.11](https://crates.io/crates/winapi-util/0.1.11) | `Unlicense OR MIT` | GPUI |
| [winapi-x86_64-pc-windows-gnu 0.4.0](https://crates.io/crates/winapi-x86_64-pc-windows-gnu/0.4.0) | `MIT/Apache-2.0` | Windows |
| [winapi 0.3.9](https://crates.io/crates/winapi/0.3.9) | `MIT/Apache-2.0` | Windows、GPUI |
| [windows_x86_64_msvc 0.52.6](https://crates.io/crates/windows_x86_64_msvc/0.52.6) | `MIT OR Apache-2.0` | GPUI |
| [windows_x86_64_msvc 0.53.1](https://crates.io/crates/windows_x86_64_msvc/0.53.1) | `MIT OR Apache-2.0` | GPUI |
| [windows-capture 1.5.0](https://crates.io/crates/windows-capture/1.5.0) | `MIT` | GPUI |
| [windows-collections 0.2.0](https://crates.io/crates/windows-collections/0.2.0) | `MIT OR Apache-2.0` | GPUI |
| [windows-core 0.57.0](https://crates.io/crates/windows-core/0.57.0) | `MIT OR Apache-2.0` | GPUI |
| [windows-core 0.61.2](https://crates.io/crates/windows-core/0.61.2) | `MIT OR Apache-2.0` | GPUI |
| [windows-future 0.2.1](https://crates.io/crates/windows-future/0.2.1) | `MIT OR Apache-2.0` | GPUI |
| [windows-implement 0.57.0](https://crates.io/crates/windows-implement/0.57.0) | `MIT OR Apache-2.0` | GPUI |
| [windows-implement 0.60.2](https://crates.io/crates/windows-implement/0.60.2) | `MIT OR Apache-2.0` | GPUI |
| [windows-interface 0.57.0](https://crates.io/crates/windows-interface/0.57.0) | `MIT OR Apache-2.0` | GPUI |
| [windows-interface 0.59.3](https://crates.io/crates/windows-interface/0.59.3) | `MIT OR Apache-2.0` | GPUI |
| [windows-link 0.1.3](https://crates.io/crates/windows-link/0.1.3) | `MIT OR Apache-2.0` | GPUI |
| [windows-link 0.2.1](https://crates.io/crates/windows-link/0.2.1) | `MIT OR Apache-2.0` | Windows、GPUI |
| [windows-numerics 0.2.0](https://crates.io/crates/windows-numerics/0.2.0) | `MIT OR Apache-2.0` | GPUI |
| [windows-registry 0.4.0](https://crates.io/crates/windows-registry/0.4.0) | `MIT OR Apache-2.0` | GPUI |
| [windows-registry 0.5.3](https://crates.io/crates/windows-registry/0.5.3) | `MIT OR Apache-2.0` | GPUI |
| [windows-result 0.1.2](https://crates.io/crates/windows-result/0.1.2) | `MIT OR Apache-2.0` | GPUI |
| [windows-result 0.3.4](https://crates.io/crates/windows-result/0.3.4) | `MIT OR Apache-2.0` | GPUI |
| [windows-strings 0.3.1](https://crates.io/crates/windows-strings/0.3.1) | `MIT OR Apache-2.0` | GPUI |
| [windows-strings 0.4.2](https://crates.io/crates/windows-strings/0.4.2) | `MIT OR Apache-2.0` | GPUI |
| [windows-sys 0.52.0](https://crates.io/crates/windows-sys/0.52.0) | `MIT OR Apache-2.0` | GPUI |
| [windows-sys 0.61.2](https://crates.io/crates/windows-sys/0.61.2) | `MIT OR Apache-2.0` | Windows、GPUI |
| [windows-targets 0.52.6](https://crates.io/crates/windows-targets/0.52.6) | `MIT OR Apache-2.0` | GPUI |
| [windows-targets 0.53.5](https://crates.io/crates/windows-targets/0.53.5) | `MIT OR Apache-2.0` | GPUI |
| [windows-threading 0.1.0](https://crates.io/crates/windows-threading/0.1.0) | `MIT OR Apache-2.0` | GPUI |
| [windows 0.57.0](https://crates.io/crates/windows/0.57.0) | `MIT OR Apache-2.0` | GPUI |
| [windows 0.61.3](https://crates.io/crates/windows/0.61.3) | `MIT OR Apache-2.0` | GPUI |
| [winnow 0.7.15](https://crates.io/crates/winnow/0.7.15) | `MIT` | Windows、Linux、GPUI |
| [winnow 1.0.5](https://crates.io/crates/winnow/1.0.5) | `MIT` | GPUI |
| [winreg 0.56.0](https://crates.io/crates/winreg/0.56.0) | `MIT` | GPUI |
| [winsafe 0.0.19](https://crates.io/crates/winsafe/0.0.19) | `MIT` | GPUI |
| [workspace-hack 0.1.0](https://crates.io/crates/workspace-hack/0.1.0) | `CC0-1.0` | GPUI |
| [writeable 0.6.4](https://crates.io/crates/writeable/0.6.4) | `Unicode-3.0` | Windows、Linux、GPUI |
| [x509-cert 0.2.5](https://crates.io/crates/x509-cert/0.2.5) | `Apache-2.0 OR MIT` | Windows、Linux |
| [xml5ever 0.18.1](https://crates.io/crates/xml5ever/0.18.1) | `MIT OR Apache-2.0` | GPUI |
| [xmlwriter 0.1.0](https://crates.io/crates/xmlwriter/0.1.0) | `MIT` | GPUI |
| [y4m 0.8.0](https://crates.io/crates/y4m/0.8.0) | `MIT` | GPUI |
| [yoke-derive 0.8.4](https://crates.io/crates/yoke-derive/0.8.4) | `Unicode-3.0` | Windows、Linux、GPUI |
| [yoke 0.8.4](https://crates.io/crates/yoke/0.8.4) | `Unicode-3.0` | Windows、Linux、GPUI |
| [zed-async-tar 0.5.0-zed](https://crates.io/crates/zed-async-tar/0.5.0-zed) | `MIT/Apache-2.0` | GPUI |
| [zed-reqwest 0.12.15-zed](https://crates.io/crates/zed-reqwest/0.12.15-zed) | `MIT OR Apache-2.0` | GPUI |
| [zed-scap 0.0.8-zed](https://crates.io/crates/zed-scap/0.0.8-zed) | `MIT` | GPUI |
| [zed-sum-tree 0.2.0](https://crates.io/crates/zed-sum-tree/0.2.0) | `Apache-2.0` | GPUI |
| [zerocopy-derive 0.8.66](https://crates.io/crates/zerocopy-derive/0.8.66) | `BSD-2-Clause OR Apache-2.0 OR MIT` | GPUI |
| [zerocopy 0.8.63](https://crates.io/crates/zerocopy/0.8.63) | `BSD-2-Clause OR Apache-2.0 OR MIT` | Windows、Linux |
| [zerocopy 0.8.66](https://crates.io/crates/zerocopy/0.8.66) | `BSD-2-Clause OR Apache-2.0 OR MIT` | GPUI |
| [zerofrom-derive 0.1.8](https://crates.io/crates/zerofrom-derive/0.1.8) | `Unicode-3.0` | Windows、Linux、GPUI |
| [zerofrom 0.1.8](https://crates.io/crates/zerofrom/0.1.8) | `Unicode-3.0` | Windows、Linux、GPUI |
| [zeroize_derive 1.5.0](https://crates.io/crates/zeroize_derive/1.5.0) | `Apache-2.0 OR MIT` | Windows、Linux、GPUI |
| [zeroize 1.9.1](https://crates.io/crates/zeroize/1.9.1) | `Apache-2.0 OR MIT` | Windows、Linux |
| [zeroize 1.9.2](https://crates.io/crates/zeroize/1.9.2) | `Apache-2.0 OR MIT` | GPUI |
| [zerotrie 0.2.5](https://crates.io/crates/zerotrie/0.2.5) | `Unicode-3.0` | Windows、Linux、GPUI |
| [zerovec-derive 0.11.7](https://crates.io/crates/zerovec-derive/0.11.7) | `Unicode-3.0` | Windows、Linux、GPUI |
| [zerovec 0.11.9](https://crates.io/crates/zerovec/0.11.9) | `Unicode-3.0` | Windows、Linux、GPUI |
| [zip 2.6.1](https://crates.io/crates/zip/2.6.1) | `MIT` | Windows、Linux、GPUI |
| [zlib-rs 0.6.8](https://crates.io/crates/zlib-rs/0.6.8) | `Zlib` | Windows、Linux |
| [zlib-rs 0.6.9](https://crates.io/crates/zlib-rs/0.6.9) | `Zlib` | GPUI |
| [zmij 1.0.23](https://crates.io/crates/zmij/1.0.23) | `MIT` | Windows、Linux、GPUI |
| [zopfli 0.8.4](https://crates.io/crates/zopfli/0.8.4) | `Apache-2.0` | Windows、Linux、GPUI |
| [zune-core 0.5.4](https://crates.io/crates/zune-core/0.5.4) | `MIT OR Apache-2.0 OR Zlib` | GPUI |
| [zune-inflate 0.2.54](https://crates.io/crates/zune-inflate/0.2.54) | `MIT OR Apache-2.0 OR Zlib` | GPUI |
| [zune-jpeg 0.5.15](https://crates.io/crates/zune-jpeg/0.5.15) | `MIT OR Apache-2.0 OR Zlib` | GPUI |
