Option Explicit

Dim fs, shell, repo, bin, build, code
Set fs = CreateObject("Scripting.FileSystemObject")
Set shell = CreateObject("WScript.Shell")
repo = fs.GetParentFolderName(WScript.ScriptFullName)
shell.CurrentDirectory = repo
bin = fs.BuildPath(repo, "target\gpui\x86_64-pc-windows-msvc\debug\dtnext-gpui.exe")

If Not fs.FileExists(bin) Then
    build = "cargo xtask gui --build-only"
    On Error Resume Next
    code = shell.Run(build, 0, True)
    If Err.Number <> 0 Then Fail "Could not start Cargo: " & Err.Description
    On Error GoTo 0
    If code <> 0 Or Not fs.FileExists(bin) Then
        Fail "Could not build the desktop app. Run this from the repository root:" & vbCrLf & build
    End If
End If

On Error Resume Next
shell.Run Quote(bin), 1, False
If Err.Number <> 0 Then Fail "Could not start the desktop app: " & Err.Description
On Error GoTo 0

Function Quote(value)
    Quote = Chr(34) & value & Chr(34)
End Function

Sub Fail(message)
    MsgBox message, vbCritical, "DoctorateNext"
    WScript.Quit 1
End Sub
