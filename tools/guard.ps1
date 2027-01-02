# Keeps the tests away from the user's own windows: real clicks and keys only go to the copy of Lumra under test,
# and pictures are only taken while nothing but our own wallpaper and windows can be in them.
Add-Type -Namespace GD -Name W -MemberDefinition @"
[DllImport("user32.dll")] public static extern IntPtr WindowFromPoint(P p);
[DllImport("user32.dll")] public static extern IntPtr GetAncestor(IntPtr h, uint f);
[DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint p);
[DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
[DllImport("user32.dll")] public static extern int GetSystemMetrics(int i);
[DllImport("user32.dll")] public static extern uint GetDpiForSystem();
[DllImport("user32.dll")] public static extern bool GetCursorPos(out P p);
[DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
[DllImport("user32.dll")] public static extern void mouse_event(uint f, int x, int y, uint d, UIntPtr e);
[DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern IntPtr FindWindow(string c, string t);
[DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
[DllImport("user32.dll")] public static extern IntPtr SetThreadDpiAwarenessContext(IntPtr c);
[DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr h, IntPtr a, int x, int y, int w, int t, uint f);
[DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out R r);
[DllImport("user32.dll")] public static extern int GetWindowLong(IntPtr h, int i);
public struct P { public int X, Y; }
public struct R { public int L, T, R2, B; }
"@
function Test-Ours([IntPtr]$h, [int[]]$more = @()) {
    $p = [uint32]0; [void][GD.W]::GetWindowThreadProcessId([GD.W]::GetAncestor($h, 2), [ref]$p)
    if ($more -contains $p) { return $true }
    $q = Get-Process -Id $p -ErrorAction SilentlyContinue
    [bool]($q -and $q.Name -eq 'lumra' -and $q.Path -like '*\target\release\lumra.exe')
}
function Screen-Width { Real-Pixels; [GD.W]::GetSystemMetrics(0) }
function Screen-Height { Real-Pixels; [GD.W]::GetSystemMetrics(1) }
function Scaled([double]$at100) { [int][Math]::Round($at100 * [GD.W]::GetDpiForSystem() / 96) }
function Real-Pixels { [void][GD.W]::SetThreadDpiAwarenessContext([IntPtr]::new(-4)) }
function Assert-Ours([int[]]$more = @()) {
    Real-Pixels
    $p = New-Object GD.W+P; [void][GD.W]::GetCursorPos([ref]$p)
    $h = [GD.W]::WindowFromPoint($p); if (Test-Ours $h $more) { return }
    $o = [uint32]0; [void][GD.W]::GetWindowThreadProcessId($h, [ref]$o); throw "the pointer at $($p.X) $($p.Y) is over a window of $((Get-Process -Id $o -ErrorAction SilentlyContinue).Name), which is not part of this test, so nothing was clicked"
}
function Assert-OurKeys([int[]]$more = @()) {
    $f = [GD.W]::GetForegroundWindow(); if (Test-Ours $f $more) { return }
    $o = [uint32]0; [void][GD.W]::GetWindowThreadProcessId($f, [ref]$o); throw "a window of $((Get-Process -Id $o -ErrorAction SilentlyContinue).Name) is in front, which is not part of this test, so no key was pressed"
}
# Covers everything with our own wallpaper and waits until it is really on top.
function To-Front([IntPtr]$h, [int[]]$more = @()) {
    if ([GD.W]::GetForegroundWindow() -eq $h) { return }
    Real-Pixels; $r = New-Object GD.W+R; [void][GD.W]::GetWindowRect($h, [ref]$r); $was = New-Object GD.W+P; [void][GD.W]::GetCursorPos([ref]$was)
    [GD.W]::mouse_event(1, 0, 0, 0, [UIntPtr]::Zero); $lifted = -not ([GD.W]::GetWindowLong($h, -20) -band 8); [void][GD.W]::SetWindowPos($h, [IntPtr](-1), 0, 0, 0, 0, 0x13); Start-Sleep -Milliseconds 100
    [void][GD.W]::SetCursorPos($r.L + (Scaled 150), $r.T + (Scaled 18)); Start-Sleep -Milliseconds 100; Assert-Ours $more
    foreach ($m in 2, 4) { [GD.W]::mouse_event($m, 0, 0, 0, [UIntPtr]::Zero); Start-Sleep -Milliseconds 60 }
    if ($lifted) { [void][GD.W]::SetWindowPos($h, [IntPtr](-2), 0, 0, 0, 0, 0x13) }
    [void][GD.W]::SetCursorPos($was.X, $was.Y); Start-Sleep -Milliseconds 150
}
function Start-Cover([string]$Picture = '', [int]$Seconds = 30) {
    $more = if ($Picture) { "-Picture `"$Picture`"" } else { '' }
    $b = Start-Process (Get-Process -Id $PID).Path -ArgumentList "-NoProfile -WindowStyle Hidden -File `"$PSScriptRoot\backdrop.ps1`" -Seconds $Seconds $more" -PassThru -WindowStyle Hidden
    for ($i = 0; $i -lt 200; $i++) {
        $h = [GD.W]::FindWindow([NullString]::Value, 'Lumra test backdrop')
        if ($h -ne [IntPtr]::Zero -and [GD.W]::IsWindowVisible($h)) {
            foreach ($top in -1, -2) { [void][GD.W]::SetWindowPos($h, [IntPtr]$top, 0, 0, 0, 0, 0x13) } # above all normal windows, without taking the keyboard
            Start-Sleep -Milliseconds 400; return $b
        }
        Start-Sleep -Milliseconds 200
    }
    Stop-Process $b -ErrorAction SilentlyContinue; throw 'the test wallpaper did not appear'
}
function Assert-Covered($x, $y, $w, $h, $cover) {
    Real-Pixels
    foreach ($i in 0..8) { foreach ($j in 0..8) {
        $p = New-Object GD.W+P; $p.X = $x + [int](($w - 1) * $i / 8); $p.Y = $y + [int](($h - 1) * $j / 8)
        if ($p.Y -ge 1196) { continue }
        $f = [GD.W]::WindowFromPoint($p); $o = [uint32]0; [void][GD.W]::GetWindowThreadProcessId($f, [ref]$o)
        if (-not (Test-Ours $f $cover.Id)) { throw "a window of $((Get-Process -Id $o -ErrorAction SilentlyContinue).Name) is in the way at $($p.X),$($p.Y), so no picture was taken" }
    } }
}
