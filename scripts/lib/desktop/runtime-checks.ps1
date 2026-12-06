function Test-DesktopListener([int]$Port, [int]$ProcessId) {
    if ($Port -lt 1 -or $Port -gt 65535 -or $ProcessId -le 0) { return $false }
    # The CIM provider used by Get-NetTCPConnection can stall on startup. Read
    # the local kernel's IPv4 table directly, preserving the exact PID/address check.
    if (-not ('Dtnext.Desktop.NativeTcp' -as [type])) {
        Add-Type -ErrorAction Stop -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
namespace Dtnext.Desktop {
    public static class NativeTcp {
        [DllImport("iphlpapi.dll", ExactSpelling = true)]
        private static extern uint GetExtendedTcpTable(IntPtr table, ref uint size,
            [MarshalAs(UnmanagedType.Bool)] bool ordered, uint addressFamily, int tableClass, uint reserved);

        public static bool IsLoopbackListener(int port, int pid) {
            uint size = 0;
            for (int attempt = 0; attempt < 4; attempt++) {
                if (size > 4 * 1024 * 1024) return false;
                int capacity = (int)size;
                IntPtr table = capacity == 0 ? IntPtr.Zero : Marshal.AllocHGlobal(capacity);
                try {
                    // AF_INET, TCP_TABLE_OWNER_PID_LISTENER.
                    uint result = GetExtendedTcpTable(table, ref size, false, 2, 3, 0);
                    if (result == 122) continue;
                    if (result != 0 || capacity < 4) return false;
                    int count = Marshal.ReadInt32(table, 0);
                    if (count < 0 || count > (capacity - 4) / 24) return false;
                    for (int i = 0; i < count; i++) {
                        int offset = 4 + i * 24;
                        if (Marshal.ReadInt32(table, offset) != 2 ||
                            Marshal.ReadInt32(table, offset + 4) != 0x0100007f ||
                            Marshal.ReadInt32(table, offset + 20) != pid) continue;
                        int bytes = Marshal.ReadInt32(table, offset + 8);
                        if ((((bytes & 0xff) << 8) | ((bytes >> 8) & 0xff)) == port) return true;
                    }
                    return false;
                } finally {
                    if (table != IntPtr.Zero) Marshal.FreeHGlobal(table);
                }
            }
            return false;
        }
    }
}
'@
    }
    return [Dtnext.Desktop.NativeTcp]::IsLoopbackListener($Port, $ProcessId)
}

function Get-DesktopClientVersion([string]$GameDir) {
    $path = Join-Path $GameDir 'Arknights_Data/globalgamemanagers'
    if ((Get-Item -LiteralPath $path).Length -gt 16MB) { throw '无法识别游戏版本。' }
    $raw = [Text.Encoding]::Latin1.GetString([IO.File]::ReadAllBytes($path))
    $versions = @([regex]::Matches($raw,
        '\x01\x00\x01\x01\x01\x00\x00\x00(?<len>[\x05-\x10])\x00\x00\x00(?<ver>[0-9]{1,3}\.[0-9]{1,3}\.[0-9]{1,5})\x00*\x01\x00\x00\x00') |
        Where-Object { $_.Groups['ver'].Length -eq [int][char]$_.Groups['len'].Value } |
        ForEach-Object { $_.Groups['ver'].Value } | Sort-Object -Unique)
    if ($versions.Count -ne 1) { throw '无法识别唯一的游戏版本，已取消私服启动。' }
    return $versions[0]
}
