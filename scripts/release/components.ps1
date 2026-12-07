#requires -Version 7.0
[CmdletBinding()]
param([Parameter(Mandatory)][ValidateSet('windows-x64-core','windows-x64-gpui','linux-x64')][string]$Platform)

function Component([string]$Id,[string]$Package,[string]$File,[string]$Path,[bool]$Check = $true,[string[]]$Features = @()) {
    [pscustomobject]@{ Id=$Id; Package=$Package; File=$File; Path=$Path; CheckHelp=$Check; Features=$Features }
}

if ($Platform -ceq 'windows-x64-gpui') {
    Component 'gui' 'dtnext-gpui' 'dtnext-gpui.exe' 'target/gpui/x86_64-pc-windows-msvc/debug/dtnext-gpui.exe' $false
    return
}

$ext = if ($Platform -ceq 'windows-x64-core') { '.exe' } else { '' }
$prefix = if ($Platform -ceq 'windows-x64-core') { 'target/debug' } else { 'bin' }
$solverPrefix = if ($Platform -ceq 'windows-x64-core') { 'target/release' } else { 'bin' }
Component 'server' 'dtnext-bin' "dtnext$ext" "$prefix/dtnext$ext"
Component 'data-package' 'data-package' "data-package$ext" "$prefix/data-package$ext"
Component 'base-plan' 'dtnext-base-plan' "dtnext-base-plan$ext" "$prefix/dtnext-base-plan$ext"
Component 'battle-solver' 'battle-solver' "battle-solver$ext" "$solverPrefix/battle-solver$ext"
Component 'bench' 'dtnext-bench' "dtnext-bench$ext" "$prefix/dtnext-bench$ext"
Component 'apk-build' 'apk-build' "apk-build$ext" "$prefix/apk-build$ext"
Component 'contract-gen' 'contract-gen' "contract-gen$ext" "$prefix/contract-gen$ext"
Component 'il2cpp-metadata' 'il2cpp-metadata' "il2cpp-metadata$ext" "$prefix/il2cpp-metadata$ext"
Component 'stronghold-env' 'dtnext-stronghold-env' "dtnext-stronghold-env$ext" "$prefix/dtnext-stronghold-env$ext" -Features 'stronghold-lab'
Component 'type-map-gen' 'type-map-gen' "type-map-gen$ext" "$prefix/type-map-gen$ext"
if ($Platform -ceq 'windows-x64-core') {
    Component 'bridge-cli' 'il2cpp-bridge' 'il2cpp-bridge.exe' 'target/debug/il2cpp-bridge.exe'
    Component 'bridge-dll' 'il2cpp-bridge' 'il2cpp_bridge.dll' 'target/debug/il2cpp_bridge.dll' $false
}
