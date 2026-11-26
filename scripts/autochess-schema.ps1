#Requires -Version 7.0
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Reference,
    [string]$Schema = (Join-Path $PSScriptRoot '../data/schemas/activity_table.json')
)
$ErrorActionPreference = 'Stop'
$schemaData = Get-Content -Raw -LiteralPath $Schema -Encoding UTF8 | ConvertFrom-Json -AsHashtable
$classes = @{}
$enums = @{}
$bases = @{}
$current = $null
foreach ($line in [IO.File]::ReadLines((Resolve-Path -LiteralPath $Reference))) {
    if ($line -match '^public (?:sealed |abstract |static )?(class|struct|enum) ([\w.]+)(?: : (.*))?') {
        $current = $Matches[2]
        if ($Matches[1] -eq 'enum') {
            $enums[$current] = @{}
        } else {
            $classes[$current] = [Collections.Generic.List[object]]::new()
            if ($Matches[3]) { $bases[$current] = $Matches[3] }
        }
        continue
    }
    if ($line -eq '}' -or $line -match '^\s*// Methods') { $current = $null }
    if (!$current) { continue }
    if ($enums.ContainsKey($current)) {
        if ($line -match '^\s+public const \S+ (\w+) = (-?\d+);') {
            $enums[$current][$Matches[1]] = [long]$Matches[2]
        }
    } elseif ($line -match '^\s+public (?!static |const |readonly )(.+?) (\w+);') {
        $classes[$current].Add(@{ Name = $Matches[2]; Type = $Matches[1] })
    }
}

function Split-TypeArguments([string]$Text) {
    $start = 0
    $depth = 0
    for ($i = 0; $i -lt $Text.Length; $i++) {
        switch ($Text[$i]) {
            '<' { $depth++ }
            '>' { $depth-- }
            ',' {
                if ($depth -eq 0) {
                    $Text.Substring($start, $i - $start).Trim()
                    $start = $i + 1
                }
            }
        }
    }
    $Text.Substring($start).Trim()
}

$scalarTypes = @{
    'System.String' = 'string'; 'System.Boolean' = 'bool'
    'System.Int32' = 'int'; 'System.UInt32' = 'uint'
    'System.Int64' = 'long'; 'System.UInt64' = 'ulong'
    'System.Byte' = 'ubyte'; 'System.SByte' = 'byte'
    'System.Int16' = 'short'; 'System.UInt16' = 'ushort'
    'System.Single' = 'float'; 'System.Double' = 'double'
}
$generated = @{}

function Convert-SchemaType([string]$Type, [bool]$Element = $false) {
    if ($scalarTypes.ContainsKey($Type)) { return $scalarTypes[$Type] }
    if ($enums.ContainsKey($Type)) {
        $schemaData.enums['enum__' + $Type.Replace('.', '_')] = $enums[$Type]
        return 'enum'
    }
    # VersionPatchData<T> serializes as its Dictionary<string, T> base.
    if ($Type -match '^Torappu.VersionPatchData<(.+)>$') {
        $Type = 'System.Collections.Generic.Dictionary<System.String,' + $Matches[1] + '>'
    }
    if ($classes.ContainsKey($Type) -and $classes[$Type].Count -eq 0 -and $bases.ContainsKey($Type)) {
        $baseType = @(Split-TypeArguments $bases[$Type])[0]
        if ($baseType -match '^System.Collections.Generic.(List|Dictionary)<') {
            return Convert-SchemaType $baseType $Element
        }
    }
    if ($Type -match '^(?:System.Collections.Generic.Dictionary|Torappu.ListDict)<(.+)>$') {
        $arguments = @(Split-TypeArguments $Matches[1])
        if ($arguments.Count -ne 2) { throw "Invalid dictionary type $Type" }
        $key = Convert-SchemaType $arguments[0] $true
        $value = Convert-SchemaType $arguments[1]
        $pair = 'dict__' + $key + '__' + $value
        $generated[$pair] = @(
            @{ name = 'Key'; type = $key; slot = 4 },
            @{ name = 'Value'; type = $value; slot = 6 }
        )
        if ($Element) {
            $wrapper = 'list_' + $pair
            $generated[$wrapper] = @(@{ name = 'Items'; type = 'vec:' + $pair; slot = 4 })
            return $wrapper
        }
        return 'vec:' + $pair
    }
    if ($Type -match '^System.Collections.Generic.List<(.+)>$' -or $Type -match '^(.+)\[\]$') {
        $item = Convert-SchemaType $Matches[1] $true
        if ($Element) {
            $wrapper = 'list_' + $item
            $generated[$wrapper] = @(@{ name = 'Items'; type = 'vec:' + $item; slot = 4 })
            return $wrapper
        }
        return 'vec:' + $item
    }
    $name = 'clz_' + $Type.Replace('.', '_')
    if ($generated.ContainsKey($name)) { return $name }
    if (!$classes.ContainsKey($Type)) { throw "Unsupported AutoChess field type $Type" }
    # Existing non-AutoChess tables already have version-matched field layouts.
    if ($Type -notmatch '^Torappu.(ActAutoChess|AutoChess)' -and $schemaData.tables.ContainsKey($name)) {
        return $name
    }
    $generated[$name] = @()
    $fields = [Collections.Generic.List[object]]::new()
    foreach ($field in $classes[$Type]) {
        $fieldType = Convert-SchemaType $field.Type
        $fieldName = [char]::ToUpperInvariant($field.Name[0]) + $field.Name.Substring(1)
        $fields.Add(@{ name = $fieldName; type = $fieldType; slot = 4 + 2 * $fields.Count })
    }
    $generated[$name] = $fields.ToArray()
    return $name
}

$null = Convert-SchemaType 'Torappu.ActAutoChessData'
$null = Convert-SchemaType 'Torappu.AutoChessData'
$oldPair = 'dict__string__clz_Torappu_VersionPatchData_1_Torappu_ActAutoChessData_'
if (!$schemaData.tables.ContainsKey($oldPair)) { throw 'Activity schema has no AutoChess version map' }
$valueField = $schemaData.tables[$oldPair] | Where-Object name -eq 'Value'
$valueField.type = Convert-SchemaType 'Torappu.VersionPatchData<Torappu.ActAutoChessData>'
foreach ($entry in $generated.GetEnumerator()) { $schemaData.tables[$entry.Key] = $entry.Value }
# The 2.7.91 declaration dump shifts both enums by one. The V3_1 FBO slots
# ModeType and ModeDifficulty agree with the 2.7.92 native metadata defaults.
$schemaData.enums['enum__Torappu_ActAutoChessModeType'] = [ordered]@{ NONE = -1; LOCAL = 0; SINGLE = 1; MULTI = 2 }
$schemaData.enums['enum__Torappu_ActAutoChessModeDifficultyType'] = [ordered]@{
    NONE = -1; TRAINING = 0; FUNNY = 1; NORMAL = 2; HARD = 3; ABYSS = 4; FAST = 5
}
$text = ConvertTo-Json -InputObject $schemaData -Depth 100 -Compress
[IO.File]::WriteAllText($Schema, $text + [Environment]::NewLine, [Text.UTF8Encoding]::new($false))
Write-Output "Updated AutoChess schema definitions from $([IO.Path]::GetFileName($Reference)), $($generated.Count) tables"
