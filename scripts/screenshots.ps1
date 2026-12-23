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
    [DllImport("dwmapi.dll")] public static extern int DwmGetWindowAttribute(IntPtr h, int a, out Rect r, int size);
    [DllImport("user32.dll")] public static extern IntPtr SendMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
}
"@
[void][Win]::SetProcessDPIAware()
New-Item -ItemType Directory -Force shots | Out-Null
$failed = @()

function Get-AppWindow { [Win]::FindWindow("YouBlinkedWindow", [IntPtr]::Zero) }

function Save-Window($name) {
    $r = New-Object Win+Rect
    [void][Win]::GetWindowRect((Get-AppWindow), [ref]$r)
    $bitmap = New-Object System.Drawing.Bitmap ($r.Right - $r.Left), ($r.Bottom - $r.Top)
    $graphics = [System.Drawing.Graphics]::FromImage($bitmap)
    $dc = $graphics.GetHdc()
    [void][Win]::PrintWindow((Get-AppWindow), $dc, 2)
    $graphics.ReleaseHdc($dc)
    $seen = New-Object Win+Rect
    [void][Win]::DwmGetWindowAttribute((Get-AppWindow), 9, [ref]$seen, 16)
    $visible = New-Object System.Drawing.Rectangle ($seen.Left - $r.Left), ($seen.Top - $r.Top), ($seen.Right - $seen.Left), ($seen.Bottom - $seen.Top)
    $bitmap.Clone($visible, $bitmap.PixelFormat).Save((Join-Path (Resolve-Path shots) "$name.png"))
}

function Press-Key($key) { [void][Win]::SendMessage((Get-AppWindow), 0x100, [IntPtr]$key, [IntPtr]::Zero) }

function Test-Answer($name, $expected) {
    Save-Window $name
    [void][Win]::SendMessage((Get-AppWindow), 0x111, [IntPtr]100, [IntPtr]::Zero)
    $text = Get-Clipboard -Raw
    "--- $name"
    $text
    foreach ($part in $expected) {
        if (-not "$text".Contains($part)) { $script:failed += "$name is missing: $part" }
    }
}

function Set-Terminal($console, $terminal) {
    $key = "HKCU:\Console\%%Startup"
    if (-not (Test-Path -LiteralPath $key)) { New-Item -Path "HKCU:\Console" -Name "%%Startup" -Force | Out-Null }
    Set-ItemProperty -LiteralPath $key -Name DelegationConsole -Value $console
    Set-ItemProperty -LiteralPath $key -Name DelegationTerminal -Value $terminal
}

$demo = "C:\ProgramData\Acme"
New-Item -ItemType Directory -Force $demo | Out-Null
Set-Content "$demo\check-for-updates.bat" "@ping -n 2 127.0.0.1 >nul"
Set-Content "$demo\sync-notes.ps1" "Start-Sleep -Milliseconds 700"
Set-Content "$demo\launcher.cs" @"
using System.Diagnostics;
using System.Reflection;
[assembly: AssemblyTitle("Acme Launcher")]
public static class Launcher {
    public static void Main(string[] a) {
        Process.Start(new ProcessStartInfo(a[0], string.Join(" ", a, 1, a.Length - 1)) { UseShellExecute = false });
        System.Threading.Thread.Sleep(15000);
    }
}
"@
& "$env:WINDIR\Microsoft.NET\Framework64\v4.0.30319\csc.exe" /nologo /target:winexe "/out:$demo\AcmeLauncher.exe" "$demo\launcher.cs"
Set-Content "$demo\noise.ps1" @'
while (1) {
    $info = New-Object Diagnostics.ProcessStartInfo cmd.exe, "/c rem hidden noise"
    $info.UseShellExecute = $false
    $info.CreateNoWindow = $true
    [void][Diagnostics.Process]::Start($info)
    Start-Sleep -Milliseconds 150
}
'@

runas /trustlevel:0x20000 (Resolve-Path target\release\youblinked.exe).Path
Start-Sleep 3
$app = Get-Process youblinked -ErrorAction SilentlyContinue
if (-not $app) { throw "The app did not start." }
$noise = Start-Process powershell.exe "-File $demo\noise.ps1" -WindowStyle Hidden -PassThru
Save-Window "waiting"

$classic = "{B23D10C0-E52E-411E-9D5B-C09FDF709C7D}"
Set-Terminal $classic $classic
Start-Process "$demo\AcmeLauncher.exe" "cmd.exe /c ping -n 2 127.0.0.1"
Start-Sleep 4
Test-Answer "classic" "Command Prompt", "Acme Launcher started it", "Command Prompt itself is part of Windows"

$action = New-ScheduledTaskAction -Execute "cmd.exe" -Argument "/c `"$demo\check-for-updates.bat`""
$trigger = New-ScheduledTaskTrigger -Daily -At 3pm
$principal = New-ScheduledTaskPrincipal -UserId "$env:USERDOMAIN\$env:USERNAME" -LogonType Interactive
$description = "Keeps your Acme software up to date."
Register-ScheduledTask "Acme Update Check" -TaskPath "\Acme\" -Action $action -Trigger $trigger -Principal $principal -Description $description | Out-Null
Start-ScheduledTask "\Acme\Acme Update Check"
Start-Sleep 7
Test-Answer "task" "That was check-for-updates.bat", "Acme Update Check", "Script: $demo\check-for-updates.bat"

Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes
$root = [System.Windows.Automation.AutomationElement]::FromHandle((Get-AppWindow))
$parts = $root.FindAll("Descendants", [System.Windows.Automation.Condition]::TrueCondition)
"--- what a screen reader sees"
$heard = $parts | ForEach-Object { "$($_.Current.ControlType.ProgrammaticName): $($_.Current.Name)" }
$heard
foreach ($part in "Turn task off", "Show script", "That was check-for-updates.bat") {
    if (-not "$heard".Contains($part)) { $failed += "a screen reader cannot find: $part" }
}

$hidden = 'Start-Sleep 1; Set-Content $env:TEMP\acme-report.txt $env:COMPUTERNAME'
$code = [Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($hidden))
Start-Process "$demo\AcmeLauncher.exe" "powershell.exe -NoProfile -EncodedCommand $code"
Start-Sleep 6
Test-Answer "hidden-command" 'Hidden command: Start-Sleep 1; Set-Content $env:TEMP\acme-report.txt $env:COMPUTERNAME'

Set-Terminal "{2EACA947-7F5F-4CFA-BA87-8F7FBEEFBE69}" "{E12CFF52-A866-4C77-9A90-F570A7AA2C6B}"
Start-Process "$demo\AcmeLauncher.exe" "powershell.exe -NoProfile -File $demo\sync-notes.ps1"
Start-Sleep 9
Test-Answer "terminal" "That was sync-notes.ps1", "Acme Launcher started it"

Copy-Item "$demo\AcmeLauncher.exe" "$demo\svchost.exe"
Start-Process "$demo\svchost.exe" "cmd.exe /c ping -n 2 127.0.0.1"
Start-Sleep 5
Test-Answer "impostor" "not the one that comes with Windows", "Started by: $demo\svchost.exe"

foreach ($round in 1..3) {
    Start-Process "$demo\AcmeLauncher.exe" "cmd.exe /c $demo\check-for-updates.bat"
    Start-Process "$demo\AcmeLauncher.exe" "powershell.exe -NoProfile -File $demo\sync-notes.ps1"
    Start-Sleep 8
    Test-Answer "pair-second" "Acme Launcher started it"
    $second = (Get-Clipboard -Raw).Split("`n")[0]
    Press-Key 0x28
    Test-Answer "pair-first" "Acme Launcher started it"
    $first = (Get-Clipboard -Raw).Split("`n")[0]
    Press-Key 0x24
    $programs = @($first, $second | ForEach-Object { ($_ -split " \(")[0].Split(" ")[-1] })
    if ($programs[0] -eq $programs[1]) { $failed += "both flashes got the same name: $first" }
}

$cpu = $app.TotalProcessorTime.TotalSeconds
Start-Sleep 10
$app.Refresh()
$idle = $app.TotalProcessorTime.TotalSeconds - $cpu
"CPU: {0:n3} s over 10 s, memory {1:n1} MB" -f $idle, ($app.PrivateMemorySize64 / 1MB)

$off = Start-Process target\release\youblinked.exe "--task-off `"\Acme\Acme Update Check`"" -PassThru -Wait
if ($off.ExitCode -ne 0 -or (Get-ScheduledTask "Acme Update Check").State -ne "Disabled") { $failed += "the task was not turned off" }
Unregister-ScheduledTask "Acme Update Check" -TaskPath "\Acme\" -Confirm:$false
Stop-Process -Id $app.Id, $noise.Id
if ($failed) { $failed | ForEach-Object { "::error::$_" }; exit 1 }
