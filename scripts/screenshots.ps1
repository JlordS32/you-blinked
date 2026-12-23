$ErrorActionPreference = "Stop"
if (-not $env:CI) { throw "This changes terminal settings and adds a scheduled task, so it only runs on a build machine." }
Add-Type -AssemblyName System.Drawing
Add-Type @"
using System;
using System.Runtime.InteropServices;
public static class Win {
    [StructLayout(LayoutKind.Sequential)] public struct Rect { public int Left, Top, Right, Bottom; }
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr FindWindow(string c, IntPtr t);
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out Rect r);
    [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr h, IntPtr dc, uint flags);
    [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
    [DllImport("user32.dll")] public static extern IntPtr SendMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
}
"@
[void][Win]::SetProcessDPIAware()
New-Item -ItemType Directory -Force shots | Out-Null

function Save-Window($name) {
    $window = [Win]::FindWindow("YouBlinkedWindow", [IntPtr]::Zero)
    $r = New-Object Win+Rect
    [void][Win]::GetWindowRect($window, [ref]$r)
    $bitmap = New-Object System.Drawing.Bitmap ($r.Right - $r.Left), ($r.Bottom - $r.Top)
    $graphics = [System.Drawing.Graphics]::FromImage($bitmap)
    $dc = $graphics.GetHdc()
    [void][Win]::PrintWindow($window, $dc, 2)
    $graphics.ReleaseHdc($dc)
    $bitmap.Save((Join-Path (Resolve-Path shots) "$name.png"))
}

function Set-Terminal($console, $terminal) {
    $key = "HKCU:\Console\%%Startup"
    if (-not (Test-Path -LiteralPath $key)) { New-Item -Path "HKCU:\Console" -Name "%%Startup" -Force | Out-Null }
    Set-ItemProperty -LiteralPath $key -Name DelegationConsole -Value $console
    Set-ItemProperty -LiteralPath $key -Name DelegationTerminal -Value $terminal
}

$demo = "C:\ProgramData\Acme\Updater"
New-Item -ItemType Directory -Force $demo | Out-Null
Set-Content "$demo\check-for-updates.bat" "@ping -n 2 127.0.0.1 >nul"
Set-Content "$demo\sync.ps1" "Start-Sleep -Milliseconds 700"

runas /trustlevel:0x20000 (Resolve-Path target\release\youblinked.exe).Path
Start-Sleep 3
$app = Get-Process youblinked
$noise = Start-Process powershell.exe "-Command while (1) { cmd /c rem background noise; Start-Sleep -Milliseconds 300 }" -WindowStyle Hidden -PassThru
Save-Window "waiting"

$classic = "{B23D10C0-E52E-411E-9D5B-C09FDF709C7D}"
Set-Terminal $classic $classic
Start-Process cmd.exe "/c ping -n 2 127.0.0.1"
Start-Sleep 4
Save-Window "classic"

$action = New-ScheduledTaskAction -Execute "cmd.exe" -Argument "/c `"$demo\check-for-updates.bat`""
$trigger = New-ScheduledTaskTrigger -Daily -At 3pm
$principal = New-ScheduledTaskPrincipal -UserId "$env:USERDOMAIN\$env:USERNAME" -LogonType Interactive
$description = "Keeps your Acme software up to date."
Register-ScheduledTask "Acme Update Check" -TaskPath "\Acme\" -Action $action -Trigger $trigger -Principal $principal -Description $description | Out-Null
Start-ScheduledTask "\Acme\Acme Update Check"
Start-Sleep 7
Save-Window "task"

Set-Terminal "{2EACA947-7F5F-4CFA-BA87-8F7FBEEFBE69}" "{E12CFF52-A866-4C77-9A90-F570A7AA2C6B}"
Get-AppxPackage *WindowsTerminal* | Select-Object Name, Version | Out-Host
Start-Process powershell.exe "-File $demo\sync.ps1"
Start-Sleep 8
Get-Process WindowsTerminal, OpenConsole, conhost -ErrorAction SilentlyContinue | Out-Host
Save-Window "terminal"

$copyButton = (425 -shl 16) -bor 60
$window = [Win]::FindWindow("YouBlinkedWindow", [IntPtr]::Zero)
[void][Win]::SendMessage($window, 0x201, [IntPtr]::Zero, [IntPtr]$copyButton)
Save-Window "copied"
"--- copied text"
Get-Clipboard -Raw
"---"

$cpu = (Get-Process -Id $app.Id).TotalProcessorTime.TotalSeconds
$started = (Get-Process -Id $app.Id).StartTime
"CPU: {0:n2} s over {1:n0} s, memory {2:n1} MB" -f $cpu, ((Get-Date) - $started).TotalSeconds, ((Get-Process -Id $app.Id).PrivateMemorySize64 / 1MB)
Unregister-ScheduledTask "Acme Update Check" -TaskPath "\Acme\" -Confirm:$false
Stop-Process -Id $app.Id, $noise.Id
