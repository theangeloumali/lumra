# Checks the folders in the dock and the grey dot of apps that run without a window. It clicks with the real mouse, so nobody
# should be using the PC. It takes about 45 seconds.
# -Folder drags one of your own folders instead of a made one. It is only added to the dock of the copy under test.
param([string]$Shots = '', [string]$Folder = '')
$ErrorActionPreference = 'Stop'; $began = Get-Date
. "$PSScriptRoot\guard.ps1"
$exe = (Resolve-Path "$PSScriptRoot\..\target\release\lumra.exe").Path
if (Get-Process lumra -ErrorAction SilentlyContinue) { 'Lumra is already running, quit it first'; exit 2 }
Add-Type -Namespace T -Name W -MemberDefinition @"
[DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern IntPtr FindWindow(string c, string t);
[DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
[DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
[DllImport("user32.dll")] public static extern IntPtr GetDlgItem(IntPtr h, int i);
[DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern IntPtr SendDlgItemMessage(IntPtr h, int i, uint m, IntPtr w, string l);
[DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr h, IntPtr a, int x, int y, int w, int t, uint f);
[DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint p);
[DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
[DllImport("user32.dll")] public static extern void keybd_event(byte k, byte s, uint f, UIntPtr e);
[DllImport("user32.dll")] public static extern void mouse_event(uint f, uint x, uint y, uint d, UIntPtr e);
"@
Real-Pixels
$mid = [int]((Screen-Width) / 2); $floor = (Screen-Height) - 1; $away = [int]((Screen-Height) / 4)
$dir = Join-Path ([IO.Path]::GetTempPath()) "lumra-stack-$(Get-Date -Format yyyyMMddHHmmss)"; $box = "$dir\Test Folder"
New-Item -ItemType Directory $dir, $box, "$box\Inside", "$dir\two", "$dir\two\Dragged", "$dir\Chosen" | Out-Null
(Get-Content "$PSScriptRoot\..\config.default.toml" -Raw).Replace('apps = "taskbar"', 'apps = "own"').Replace('hide_windows_taskbar = true', 'hide_windows_taskbar = false').Replace('files = true', 'files = false') | Set-Content "$dir\config.toml"
Add-Content "$dir\config.toml" "`n[files]`nonly = `"$(if ($Folder) { Split-Path $Folder } else { $dir })`"" # only from there may the test drag
Set-Content "$dir\pins.txt" 'C:\Windows\System32\winver.exe'; Set-Content "$dir\folders.txt" "$box | name"
'b', 'a', 'c' | ForEach-Object { Set-Content "$box\$_.txt" $_; Start-Sleep -Milliseconds 30 }; Set-Content "$box\Inside\deep.txt" 'x'
Copy-Item "$PSScriptRoot\..\assets\folds-dark.png" "$box\picture.png"
& "$env:WINDIR\Microsoft.NET\Framework64\v4.0.30319\csc.exe" /nologo /target:winexe "/out:$dir\staying.exe" "$PSScriptRoot\testapp.cs" | Out-Null
$env:LUMRA_CONFIG = $dir; $script:bad = 0
function Check($name, $ok, $more = '') { if (-not $ok) { $script:bad++ }; "{0}  {1} {2}" -f ($(if ($ok) { 'PASS' } else { 'FAIL' })), $name, $more }
function Win($n) { [T.W]::FindWindow('LumraWindow', "Lumra $n") }
function Desk { $p = [uint32]0; [void][T.W]::GetWindowThreadProcessId((Win main), [ref]$p); $p }
function Ask($what, $file) { Remove-Item "$dir\$file" -ErrorAction SilentlyContinue; & $exe $what; for ($i = 0; $i -lt 60 -and -not ((Test-Path "$dir\$file") -and (Get-Item "$dir\$file").Length); $i++) { Start-Sleep -Milliseconds 25 }; Start-Sleep -Milliseconds 30; @(Get-Content "$dir\$file") }
function Tiles { Ask 'dock-list' 'dock.txt' }
function Tile($like) { @(Tiles) -like $like | Select-Object -First 1 }
function Sheet { Ask 'folder-list' 'folder.txt' }
function Until($what, $most = 4000) { $t = [Diagnostics.Stopwatch]::StartNew(); while ($t.ElapsedMilliseconds -lt $most) { if (& $what) { return $true }; Start-Sleep -Milliseconds 100 }; $false }
function Click($x, $y) { [void][T.W]::SetCursorPos($x, $y); Start-Sleep -Milliseconds 250; Assert-Ours; [T.W]::mouse_event(2, 0, 0, 0, [UIntPtr]::Zero); Start-Sleep -Milliseconds 40; [T.W]::mouse_event(4, 0, 0, 0, [UIntPtr]::Zero); Start-Sleep -Milliseconds 350 }
function Click-Tile($like) { # it may grow and move under the mouse, so the place is asked twice
    foreach ($i in 1, 2) { $l = Tile $like; if ($l -notmatch 'x=(-?\d+) y=(-?\d+)') { throw "no icon like $like" }; [void][T.W]::SetCursorPos([int]$Matches[1], [int]$Matches[2]); Start-Sleep -Milliseconds 300 }
    Click ([int]$Matches[1]) ([int]$Matches[2]) }
function Click-On($name) { $l = @(Sheet) -like "$name | *" | Select-Object -First 1; $f = $l -split ' \| '; Click ([int]$f[1]) ([int]$f[2]) }
function Names { @(Sheet | Select-Object -Skip 1 | ForEach-Object { ($_ -split ' \| ')[0] }) -join ',' }
function Menu-Key($k) { [void][T.W]::PostMessage((Win menu), 0x100, [IntPtr]$k, [IntPtr]0); Start-Sleep -Milliseconds 120 }
function Index($like) { $i = 0; foreach ($l in Tiles) { if ($l -like $like) { return $i }; $i++ }; -1 }
function Shot($n, $x = 460, $y = 560, $w = 1000, $h = 632) { if ($Shots) { Assert-Covered $x $y $w $h $back; & "$PSScriptRoot\shot.ps1" -X $x -Y $y -W $w -H $h -Out "$Shots\$n.png" } }
$back = Start-Cover -Seconds 100; $app = $null
try {
    Start-Process $exe; [void](Until { (Win main) -ne 0 -and (Tile '*lumra:folder:*') } 8000); Start-Sleep 1
    $first = Desk
    $t = @(Tiles); Check 'the folder stands beside the bin' ($t[-2] -like 'Test Folder |*' -and $t[-2] -like '*pinned=false*') "$($t.Count) icons"
    Click-Tile 'Test Folder |*'; Check 'a click opens it' (Until { (Sheet)[0] -like 'open=true*' }) (Sheet)[0]
    Check 'folders come first, then names' ((Names) -eq 'Inside,a.txt,b.txt,c.txt,picture.png,Files') (Names)
    [void][T.W]::SetCursorPos($mid, $away); Start-Sleep -Milliseconds 700; Shot 'stack-open'
    Click-On 'Inside'; Check 'a folder in it opens on the same sheet' ((Sheet)[0] -like '*deeper=true items=1*' -and (Names) -eq 'deep.txt,Files,Back') (Names)
    Click-On 'Back'; Check 'and there is a way back' ((Sheet)[0] -like '*deeper=false items=5*')
    Set-Content "$box\new.txt" 'n'; Check 'a new file appears by itself' (Until { (Names) -match 'new.txt' })
    Click-Tile 'Test Folder |*'; Check 'a second click closes it' ((Sheet)[0] -like 'open=false*')
    Click-Tile 'Test Folder |*'; [void](Until { (Sheet)[0] -like 'open=true*' }); Click-On 'a.txt'
    Check 'a click on a file opens it' ((Get-Content "$dir\files.txt" -Raw -ErrorAction SilentlyContinue) -match 'a\.txt') ((Get-Content "$dir\files.txt" -ErrorAction SilentlyContinue) -replace '.*\\', '')
    Check 'and closes the sheet' ((Sheet)[0] -like 'open=false*')
    [void][T.W]::SetCursorPos($mid, $away); $i = Index 'Test Folder |*'; & $exe dock-menu $i; Start-Sleep -Milliseconds 400; Shot 'stack-menu'
    1..3 | ForEach-Object { Menu-Key 0x28 }; Menu-Key 0x0D; Check 'sorting is remembered' ((Get-Content "$dir\folders.txt" -Raw) -match '\| modified') ((Get-Content "$dir\folders.txt")[-1] -replace '.*\|', '|')
    Click-Tile 'Test Folder |*'; [void](Until { (Sheet)[0] -like 'open=true*' }); Check 'the newest is first then' ((Names) -match '^new.txt,') (Names)
    [void][T.W]::PostMessage((Win folder), 0x100, [IntPtr]0x1B, [IntPtr]0); Start-Sleep -Milliseconds 200; Check 'Escape closes it' ((Sheet)[0] -like 'open=false*')

    $app = Start-Process "$dir\staying.exe" -ArgumentList 'stay', "`"$dir`"" -PassThru
    Check 'a new app gets a dot' (Until { (Tile '*staying.exe*') -match 'windows=1' } 6000)
    [void]$app.CloseMainWindow(); $sw = [Diagnostics.Stopwatch]::StartNew()
    Check 'it stays, with a grey dot, when it goes on without a window' (Until { (Tile '*staying.exe*') -match 'background \| windows=0' } 5000) "$($sw.ElapsedMilliseconds) ms"
    [void][T.W]::SetCursorPos($mid, $away); Start-Sleep -Milliseconds 500; Shot 'stack-dot' 700 1060 520 130
    $i = Index '*staying.exe*'; & $exe dock-menu $i; Start-Sleep -Milliseconds 400; Shot 'stack-stop'; Menu-Key 0x26; Menu-Key 0x26; Menu-Key 0x26; Menu-Key 0x0D
    Check 'Stop Running in Background ends it' ($app.WaitForExit(4000)); Check 'in the polite way' ((Get-Content "$dir\ended.txt" -ErrorAction SilentlyContinue) -eq 'WindowsShutDown') (Get-Content "$dir\ended.txt" -ErrorAction SilentlyContinue)
    Check 'and its icon goes' (Until { -not (Tile '*staying.exe*') } 5000)
    $app = Start-Process "$dir\staying.exe" -ArgumentList 'go', "`"$dir`"" -PassThru; [void](Until { (Tile '*staying.exe*') -match 'windows=1' } 6000)
    [void]$app.CloseMainWindow(); Check 'an app that really ends leaves the dock' (Until { -not (Tile '*staying.exe*') } 5000)

    # A folder dragged out of our own Files, with the real mouse.
    $from = if ($Folder) { $Folder } else { "$dir\two\Dragged" }; $leaf = Split-Path $from -Leaf
    & $exe files (Split-Path $from); Start-Sleep 2
    $l = Ask 'files-list' 'files-list.txt'; if (@($l -match "^Item\(\d+\) \S+ $([regex]::Escape($leaf)) \|")[0] -notmatch '\| (-?\d+) (-?\d+) (-?\d+) (-?\d+)') { throw 'Files does not show the folder' }
    $x = [int]$Matches[1] + 60; $y = [int](([int]$Matches[2] + [int]$Matches[4]) / 2); if ([int]$Matches[4] - [int]$Matches[2] -gt 60) { $x = [int](([int]$Matches[1] + [int]$Matches[3]) / 2); $y = [int]$Matches[2] + 50 }
    foreach ($q in Get-Process lumra | Where-Object { $_.MainWindowHandle -and $_.Id -ne $first }) { [void][T.W]::SetWindowPos($q.MainWindowHandle, [IntPtr]-1, 0, 0, 0, 0, 0x13) }; Start-Sleep -Milliseconds 300
    if ((Tile 'Test Folder |*') -notmatch 'x=(-?\d+) y=(-?\d+)') { throw 'no folder in the dock' }; $tx = [int]$Matches[1]; $ty = [int]$Matches[2]
    [void][T.W]::SetCursorPos($x, $y); Start-Sleep -Milliseconds 300; Assert-Ours; [T.W]::mouse_event(2, 0, 0, 0, [UIntPtr]::Zero)
    try { foreach ($k in 1..30) { [void][T.W]::SetCursorPos([int]($x + ($tx - $x) * $k / 30), [int]($y + ($ty - $y) * $k / 30)); Start-Sleep -Milliseconds 20 }; Start-Sleep -Milliseconds 400; if (-not $Folder) { Shot 'stack-drag' } # not with your own files in it
        $q = New-Object GD.W+P; [void][GD.W]::GetCursorPos([ref]$q); if ([GD.W]::WindowFromPoint($q) -ne (Win dock)) { [T.W]::keybd_event(0x1B, 0, 0, [UIntPtr]::Zero); [T.W]::keybd_event(0x1B, 0, 2, [UIntPtr]::Zero); throw 'the folder is not over the dock, so the drag was called off' } } finally { [T.W]::mouse_event(4, 0, 0, 0, [UIntPtr]::Zero) }
    Check 'a folder dragged into the dock stays there' (Until { Tile "$leaf |*" }) "$leaf, $(@(Tiles).Count) icons"; Check 'and is still in its place' (Test-Path $from)
    Get-Process lumra | Where-Object { $_.MainWindowHandle -and $_.Id -ne $first } | ForEach-Object { [void]$_.CloseMainWindow() } # not the desktop itself, that would end its dock
    # Windows' own window for choosing one.
    & $exe folder-ask; [void](Until { [T.W]::FindWindow('#32770', 'Choose a folder for the dock') -ne 0 }); $h = [T.W]::FindWindow('#32770', 'Choose a folder for the dock'); Start-Sleep 1
    if ($h -ne 0) { [void][T.W]::SendDlgItemMessage($h, 1152, 0xC, [IntPtr]0, "$dir\Chosen"); Start-Sleep -Milliseconds 300; [void][T.W]::PostMessage([T.W]::GetDlgItem($h, 1), 0xF5, [IntPtr]0, [IntPtr]0) } # a click on Select Folder
    Check 'Add Folder... adds the chosen one' (Until { Tile 'Chosen |*' }) "$(@(Tiles).Count) icons"

    # A dock that hides.
    (Get-Content "$dir\config.toml" -Raw).Replace('autohide = false', 'autohide = true') | Set-Content "$dir\config.toml"; [void][T.W]::SetCursorPos($mid, $away)
    Check 'the dock hides when told to' (Until { -not [T.W]::IsWindowVisible((Win dock)) } 5000)
    [void][T.W]::SetCursorPos($mid, $floor); [void](Until { [T.W]::IsWindowVisible((Win dock)) }); Start-Sleep -Milliseconds 500; Click-Tile 'Test Folder |*'; [void](Until { (Sheet)[0] -like 'open=true*' })
    [void][T.W]::SetCursorPos($mid, $away); Start-Sleep -Milliseconds 1500; Check 'it stays out while a folder is open' ([T.W]::IsWindowVisible((Win dock)) -and (Sheet)[0] -like 'open=true*')
    [void][T.W]::PostMessage((Win folder), 0x100, [IntPtr]0x1B, [IntPtr]0); Check 'and leaves after that' (Until { -not [T.W]::IsWindowVisible((Win dock)) })
    (Get-Content "$dir\config.toml" -Raw).Replace('autohide = true', 'autohide = false') | Set-Content "$dir\config.toml"; [void](Until { [T.W]::IsWindowVisible((Win dock)) } 5000)

    $i = Index 'Test Folder |*'; & $exe dock-menu $i; Start-Sleep -Milliseconds 300; 1..5 | ForEach-Object { Menu-Key 0x28 }; Menu-Key 0x0D
    Check 'Remove from Dock takes the folder away' (Until { -not (Tile 'Test Folder |*') }); Check 'and it is still on the disk' (Test-Path "$box\a.txt")
    $p = Get-Process -Id $first -ErrorAction SilentlyContinue; Check 'no crash happened' ([bool]$p)
    $a = $p.TotalProcessorTime; Start-Sleep 4; $p.Refresh(); "      at rest: $(($p.TotalProcessorTime - $a).TotalMilliseconds) ms of processor time in 4 s, private $([math]::Round($p.PrivateMemorySize64/1MB,1)) MB"
} finally { & $exe quit; Start-Sleep 1; Get-Process lumra -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq $exe -and $_.StartTime -gt $began } | Stop-Process -ErrorAction SilentlyContinue; foreach ($q in $back, $app) { if ($q -and -not $q.HasExited) { Stop-Process $q -ErrorAction SilentlyContinue } } }
Check 'no process left behind' (-not (Get-Process lumra -ErrorAction SilentlyContinue))
if ($script:bad) { "$script:bad check(s) failed"; exit 1 } else { 'all checks passed' }
