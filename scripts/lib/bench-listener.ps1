function Test-DesktopListener([int]$Port, [int]$ProcessId) {
    if ($Port -lt 1 -or $Port -gt 65535 -or $ProcessId -le 0) { return $false }
    # Get-NetTCPConnection 依赖的 CIM 提供程序可能在启动时阻塞。
    if (-not ('Dtnext.Desktop.NativeTcp' -as [type])) {
        Add-Type -ErrorAction Stop -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
namespace Dtnext.Desktop {
    public static class NativeTcp {
        private const uint AF_INET = 2;
        private const int TCP_TABLE_OWNER_PID_LISTENER = 3;
        private const uint ERROR_INSUFFICIENT_BUFFER = 122;
        private const int MIB_TCP_STATE_LISTEN = 2;
        private const int LoopbackAddress = 0x0100007f;
        private const int HeaderBytes = sizeof(uint);
        private const int RowBytes = 6 * sizeof(uint);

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
                    uint result = GetExtendedTcpTable(table, ref size, false, AF_INET, TCP_TABLE_OWNER_PID_LISTENER, 0);
                    if (result == ERROR_INSUFFICIENT_BUFFER) continue;
                    if (result != 0 || capacity < HeaderBytes) return false;
                    int count = Marshal.ReadInt32(table, 0);
                    if (count < 0 || count > (capacity - HeaderBytes) / RowBytes) return false;
                    for (int i = 0; i < count; i++) {
                        int offset = HeaderBytes + i * RowBytes;
                        if (Marshal.ReadInt32(table, offset) != MIB_TCP_STATE_LISTEN ||
                            Marshal.ReadInt32(table, offset + 4) != LoopbackAddress ||
                            Marshal.ReadInt32(table, offset + 20) != pid) continue;
                        short networkPort = Marshal.ReadInt16(table, offset + 8);
                        if ((ushort)System.Net.IPAddress.NetworkToHostOrder(networkPort) == port) return true;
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
