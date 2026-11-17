# Official Android IL2CPP feasibility — 2026-11-15

The live official Android download route was followed and its actual APK inspected with HTTP Range. No APK or game process was executed. The current official route resolves to client **2.7.91 / versionCode 210**, package `com.hypergryph.arknights`.

- Entry: `https://ak.hypergryph.com/downloads/android_lastest`
- Redirected APK: `https://ak.hycdn.cn/GzD1CpaWgmSq1wew/79.0/package/1/1/Android/79.0.0_R4C8v7EmosKsRK1Q/arknights-hg-2791.apk`
- APK total: **1,934,292,597 bytes**. Valid range responses: HTTP206, exact Content-Range, pinned ETag `"69487D92EC454A4D150C14A667B0BAEC-400"`.
- Native ABIs in ZIP central directory: **arm64-v8a, armeabi-v7a**. No x86/x86_64 native ABI is present.
- Engine asset header: **2021.3.39f1**, serialized file format22.
- Embedded Android hot-update baseline: `26-10-20-02-58-35-26979014`. This is the APK baseline, not a claim that current downloaded hot updates equal it.

| Inspected official member | ELF machine | Uncompressed bytes | ZIP compressed bytes |
| --- | ---: | ---: | ---: |
| arm64-v8a/libil2cpp.so | 183(AArch64) | 221,656,544 | 66,519,681 |
| arm64-v8a/libunity.so | 183(AArch64) | 20,061,744 | 8,940,006 |

Each complete compressed member was streamed through a bounded decompressor with declared-size and ZIP CRC validation; a SHA256 was computed, while only the8MiB ELF prefix and small dynamic segment were retained. No complete `.so` or1.93GB APK was stored. Full hashes and program headers are in `evidence.json`.

Actual `DT_NEEDED`:

- `libil2cpp.so`: `liblog.so`, `libm.so`, `libdl.so`, `libc.so`, `libstdc++.so`, `libtprt.so`.
- `libunity.so`: `libmain.so`, `libandroid.so`, `liblog.so`, `libz.so`, `libEGL.so`, `libm.so`, `libdl.so`, `libc.so`, `libstdc++.so`, `libtprt.so`.
- The original `libmain.so` and `libtprt.so` are also AArch64 and have defined `JNI_OnLoad` exports. They were statically inspected without modification.

The Unity dynamic symbol table has actual undefined imports for `ALooper_*`, `ANativeWindow_*`, `__android_log_*` and `__system_property_*`, and defined `JNI_OnLoad`/`JNI_OnUnload`. This is an Android/JNI runtime target, not a directly loadable x86_64/glibc engine replacement. The current Windows `UnityMain` host cannot simply substitute this library.

The Android metadata header begins with **0x12724394**, rather than the ordinary IL2CPP metadata magic. This was a bounded prefix-only check; the full metadata member CRC was not checked. Preserve its original runtime initialization/dependencies; no protection bypass was attempted.

## Interpretation

The inspected Android `libil2cpp.so` is221.66MB versus the verified Windows GameAssembly223.11MB; the native logic library alone is not substantially smaller. Avoiding Wine could still reduce the surrounding compatibility environment, but on the existing x86_64 server that must be compared against AArch64 translation plus Android/Bionic/JNI context. No runtime, RAM or speed benefit has been measured for this route.

Smallest next proof: construct an owned, offline AArch64+Bionic loader context with unmodified official dependencies, first validate library loading and Unity JNI initialization, then match the original Android data/metadata and drive a real native replay. On x86_64 this also requires architecture translation. A real same-fixture result/cgroup memory/disk benchmark is required before replacing the current release/Wine route.

## Evidence limits

- The IL2CPP dynamic symbol table is outside the retained8MiB prefix. Its selected names are `.dynstr` evidence only; their defined/imported status is intentionally unknown.
- The Unity symbol table was fully parsed from its retained prefix.
- Successful inspection passes transferred approximately74.64MiB. Including one discarded parser attempt, total data-range transfer was approximately138.08MiB, plus the small official webpage/JS discovery responses.
- No APK install/execute, emulator access, account/config read, server access, or protection modification occurred.
