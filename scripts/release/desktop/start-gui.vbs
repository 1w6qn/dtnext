Option Explicit

Dim fs, shell, root, gui, code, drive
Set fs = CreateObject("Scripting.FileSystemObject")
Set shell = CreateObject("WScript.Shell")
root = fs.GetParentFolderName(WScript.ScriptFullName)
drive = UCase(fs.GetDriveName(root))
If Len(drive) <> 2 Or drive < "D:" Or drive > "Z:" Then
    Fail "请先将整个桌面包解压到 D 至 Z 盘的可写目录。"
End If
shell.CurrentDirectory = root
gui = fs.BuildPath(root, "target\gpui\x86_64-pc-windows-msvc\debug\dtnext-gpui.exe")
If Not fs.FileExists(gui) Or Not fs.FileExists("target\debug\dtnext.exe") Or _
        Not fs.FileExists("target\debug\data-package.exe") Or Not fs.FileExists("scripts\gpui\save-overview.ps1") Or _
        Not fs.FileExists("build-manifest.json") Then
    Fail "桌面包不完整。请重新解压整个桌面包，保留目录结构。"
End If

On Error Resume Next
code = shell.Run("pwsh.exe -NoLogo -NoProfile -NonInteractive -Command ""if ($PSVersionTable.PSVersion.Major -lt 7) { exit 1 }""", 0, True)
If Err.Number <> 0 Or code <> 0 Then
    Fail "请安装 PowerShell 7 或更高版本，并确认可通过 PATH 运行 pwsh.exe。"
End If
On Error GoTo 0
If Not fs.FileExists(shell.ExpandEnvironmentStrings("%SystemRoot%\System32\vcruntime140.dll")) Then
    Fail "请安装 Microsoft Visual C++ 2015–2022 x64 运行库后重试。"
End If
On Error Resume Next
shell.Run Chr(34) & gui & Chr(34), 1, False
If Err.Number <> 0 Then Fail "无法启动桌面控制台。请检查 x64 Visual C++ 运行库和系统图形组件。" & vbCrLf & Err.Description
On Error GoTo 0

Sub Fail(message)
    MsgBox message, vbCritical, "DoctorateNext"
    WScript.Quit 1
End Sub
