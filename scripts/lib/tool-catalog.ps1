# Shared tool identities. Platform packaging and version management select their
# own subsets without inventing a second package/file mapping.
function Get-DtnextToolCatalog {
    [ordered]@{
        'server' = @{ Package='dtnext-bin'; WindowsPath='target/debug/dtnext.exe'; UnixPath='bin/dtnext'; Label='服务端'; Group='server'; Versioned=$true }
        'match-authority' = @{ Package='dtnext-net'; WindowsPath='target/debug/dtnext-match-authority.exe'; UnixPath='bin/dtnext-match-authority'; Label='联机房间服务' }
        'data-package' = @{ Package='data-package'; WindowsPath='target/debug/data-package.exe'; UnixPath='bin/data-package'; Label='资源打包器'; Group='server'; Versioned=$true }
        'base-plan' = @{ Package='dtnext-base-plan'; WindowsPath='target/debug/dtnext-base-plan.exe'; UnixPath='bin/dtnext-base-plan'; Label='基建规划器'; Group='base-plan'; Versioned=$true }
        'battle-solver' = @{ Package='battle-solver'; WindowsPath='target/release/battle-solver.exe'; UnixPath='bin/battle-solver'; Label='原生战斗求解器'; Group='battle-solver'; Versioned=$true }
        'bench' = @{ Package='dtnext-bench'; WindowsPath='target/debug/dtnext-bench.exe'; UnixPath='bin/dtnext-bench' }
        'apk-build' = @{ Package='apk-build'; WindowsPath='target/debug/apk-build.exe'; UnixPath='bin/apk-build' }
        'contract-gen' = @{ Package='contract-gen'; WindowsPath='target/debug/contract-gen.exe'; UnixPath='bin/contract-gen' }
        'il2cpp-metadata' = @{ Package='il2cpp-metadata'; WindowsPath='target/debug/il2cpp-metadata.exe'; UnixPath='bin/il2cpp-metadata' }
        'stronghold-env' = @{ Package='dtnext-stronghold-env'; WindowsPath='target/debug/dtnext-stronghold-env.exe'; UnixPath='bin/dtnext-stronghold-env'; Features=@('stronghold-lab') }
        'type-map-gen' = @{ Package='type-map-gen'; WindowsPath='target/debug/type-map-gen.exe'; UnixPath='bin/type-map-gen' }
        'bridge-cli' = @{ Package='il2cpp-bridge'; WindowsPath='target/debug/il2cpp-bridge.exe'; Label='客户端桥工具'; Group=$null; Versioned=$true }
        'bridge-dll' = @{ Package='il2cpp-bridge'; WindowsPath='target/debug/il2cpp_bridge.dll'; Label='客户端桥 DLL（构建产物）'; Group=$null; Versioned=$true; CheckHelp=$false }
        'gui' = @{ Package='dtnext-gpui'; WindowsPath='target/gpui/x86_64-pc-windows-msvc/debug/dtnext-gpui.exe'; Label='Windows 桌面控制台'; Group=$null; Versioned=$true; CheckHelp=$false; Gui=$true }
    }
}
