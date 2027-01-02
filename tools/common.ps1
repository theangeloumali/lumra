# Settings shared by install.ps1 and uninstall.ps1. All of them belong to this user only and need no admin rights.
$Home2 = Join-Path $env:USERPROFILE '.config\lumra'
$Exe = Join-Path $Home2 'lumra.exe'
$Before = Join-Path $Home2 'before.json'
$Link = Join-Path ([Environment]::GetFolderPath('Programs')) 'Lumra.lnk'
$RunKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
$cdm = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\ContentDeliveryManager'
$adv = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced'
# Silent app installs, tips, suggestions and ads. 0 means off.
$Quiet = @(
    foreach ($n in 'SilentInstalledAppsEnabled', 'OemPreInstalledAppsEnabled', 'PreInstalledAppsEnabled', 'SoftLandingEnabled', 'SystemPaneSuggestionsEnabled',
        'SubscribedContent-310093Enabled', 'SubscribedContent-338388Enabled', 'SubscribedContent-338389Enabled', 'SubscribedContent-338393Enabled', 'SubscribedContent-353694Enabled', 'SubscribedContent-353696Enabled') { , @($cdm, $n) }
    , @($adv, 'Start_IrisRecommendations')
    , @($adv, 'ShowSyncProviderNotifications')
    , @('HKCU:\Software\Microsoft\Windows\CurrentVersion\UserProfileEngagement', 'ScoobeSystemSettingEnabled')
    , @('HKCU:\Software\Microsoft\Windows\CurrentVersion\AdvertisingInfo', 'Enabled')
)
# Windows waits until the PC is idle before it starts the programs that belong to signing in. 0 means it does not wait.
$ser = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Explorer\Serialize'
$Early = @(@($ser, 'StartupDelayInMSec'), @($ser, 'WaitForIdleState'))
# On the lock screen: widgets (weather, stocks and so on), tips, and Windows' own changing pictures.
$lck = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Lock Screen'
$Lock = @(@($lck, 'LockScreenWidgetsEnabled'), @($cdm, 'RotatingLockScreenEnabled'), @($cdm, 'RotatingLockScreenOverlayEnabled'), @($cdm, 'SubscribedContent-338387Enabled'))
Add-Type -Namespace Lumra -Name Desk -MemberDefinition '[DllImport("user32.dll", CharSet=CharSet.Unicode, SetLastError=true)] public static extern bool SystemParametersInfo(uint a, uint b, string c, uint d);'
# A value that is not there has to be a real $null: Windows PowerShell 5.1 would write "nothing" into before.json as {}.
function Read-Value($key, $name) { $i = Get-ItemProperty -Path $key -ErrorAction SilentlyContinue; if ($i -and $i.PSObject.Properties[$name]) { $i.$name } else { $null } }
# Puts one value back to what before.json says. A {} in there also means that there was none.
function Set-Old($v) {
    if ($null -eq $v.old -or $v.old -is [Management.Automation.PSCustomObject]) { Remove-ItemProperty $v.key $v.name -ErrorAction SilentlyContinue } else { Set-ItemProperty $v.key $v.name $v.old -Type DWord }
}
function Save-Before($b) {
    $json = $b | ConvertTo-Json -Depth 4
    [regex]::Replace($json, '[^\x00-\x7f]', { '\u{0:x4}' -f [int]$args[0].Value[0] }) | Set-Content $Before
}
# Switches values off and first writes down what they were, but only the first time, so uninstall.ps1 can put them back.
function Set-Off($list) {
    $b = Get-Content $Before -Raw | ConvertFrom-Json
    $new = @($list | Where-Object { $q = $_; -not ($b.values | Where-Object { $_.key -eq $q[0] -and $_.name -eq $q[1] }) })
    if ($new) { $b.values = @($b.values) + @($new | ForEach-Object { [pscustomobject]@{ key = $_[0]; name = $_[1]; old = Read-Value $_[0] $_[1] } }); Save-Before $b }
    foreach ($q in $list) { if (-not (Test-Path $q[0])) { New-Item $q[0] -Force | Out-Null }; Set-ItemProperty $q[0] $q[1] 0 -Type DWord }
}
# Puts single values back to what they were.
function Set-Back($list) {
    $b = Get-Content $Before -Raw | ConvertFrom-Json
    foreach ($q in $list) {
        $v = $b.values | Where-Object { $_.key -eq $q[0] -and $_.name -eq $q[1] }
        if (-not $v) { continue }   # never changed by us
        Set-Old $v
    }
}
function Set-Wallpaper($path) { [void][Lumra.Desk]::SystemParametersInfo(20, 0, $path, 3) }
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
namespace Lumra {
    [ComImport, Guid("43826D1E-E718-42EE-BC55-A1E261C37BFE"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    public interface IShellItem {
        void BindToHandler(IntPtr context, ref Guid handler, ref Guid kind, out IntPtr found);
        void GetParent(out IShellItem parent);
        [return: MarshalAs(UnmanagedType.LPWStr)] string GetDisplayName(uint form);
    }
    [ComImport, Guid("B63EA76D-1F85-456F-A19C-48159EFA858B"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    public interface IShellItemArray {
        void BindToHandler(IntPtr context, ref Guid handler, ref Guid kind, out IntPtr found);
        void GetPropertyStore(int flags, ref Guid kind, out IntPtr found);
        void GetPropertyDescriptionList(IntPtr key, ref Guid kind, out IntPtr found);
        void GetAttributes(int how, uint mask, out uint found);
        uint GetCount();
        IShellItem GetItemAt(uint index);
    }
    [ComImport, Guid("B92B56A9-8B55-4E14-9A89-0199BBB6F93B"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    public interface IDesktopWallpaper {
        void SetWallpaper([MarshalAs(UnmanagedType.LPWStr)] string monitor, [MarshalAs(UnmanagedType.LPWStr)] string picture);
        [return: MarshalAs(UnmanagedType.LPWStr)] string GetWallpaper([MarshalAs(UnmanagedType.LPWStr)] string monitor);
        [return: MarshalAs(UnmanagedType.LPWStr)] string GetMonitorDevicePathAt(uint index);
        uint GetMonitorDevicePathCount();
        void GetMonitorRECT([MarshalAs(UnmanagedType.LPWStr)] string monitor, IntPtr place);
        void SetBackgroundColor(uint color);
        uint GetBackgroundColor();
        void SetPosition(int position);
        int GetPosition();
        void SetSlideshow(IShellItemArray items);
        IShellItemArray GetSlideshow();
        void SetSlideshowOptions(int options, uint tick);
        void GetSlideshowOptions(out int options, out uint tick);
        void AdvanceSlideshow([MarshalAs(UnmanagedType.LPWStr)] string monitor, int direction);
        int GetStatus();
    }
    public static class Walls {
        const int SlideshowIsSet = 2;
        const uint FileSystemPath = 0x80058000;
        [DllImport("shell32.dll", CharSet = CharSet.Unicode, PreserveSig = false)] static extern void SHParseDisplayName(string name, IntPtr context, out IntPtr id, uint ask, out uint found);
        [DllImport("shell32.dll", PreserveSig = false)] static extern void SHCreateShellItemArrayFromIDLists(uint count, IntPtr[] ids, out IShellItemArray items);
        static IDesktopWallpaper Desktop() { return (IDesktopWallpaper)Activator.CreateInstance(Type.GetTypeFromCLSID(new Guid("C2CF3110-460E-4FC1-B9D0-8A1C0C9CC4BD"))); }
        public static string[] Monitors() {
            var desktop = Desktop();
            var all = new string[desktop.GetMonitorDevicePathCount()];
            for (uint i = 0; i < all.Length; i++) all[i] = desktop.GetMonitorDevicePathAt(i);
            return all;
        }
        public static string Picture(string monitor) { return Desktop().GetWallpaper(monitor); }
        public static void Show(string monitor, string picture) { Desktop().SetWallpaper(monitor, picture); }
        public static int Position() { return Desktop().GetPosition(); }
        public static void Place(int position) { Desktop().SetPosition(position); }
        public static string[] Slides() {
            var desktop = Desktop();
            if ((desktop.GetStatus() & SlideshowIsSet) == 0) return new string[0];
            var items = desktop.GetSlideshow();
            var paths = new string[items.GetCount()];
            for (uint i = 0; i < paths.Length; i++) paths[i] = items.GetItemAt(i).GetDisplayName(FileSystemPath);
            return paths;
        }
        public static uint[] Pace() { int options; uint tick; Desktop().GetSlideshowOptions(out options, out tick); return new[] { (uint)options, tick }; }
        public static void Play(string[] paths, int options, uint tick) {
            var ids = new IntPtr[paths.Length];
            try {
                uint found; IShellItemArray items;
                for (var i = 0; i < ids.Length; i++) SHParseDisplayName(paths[i], IntPtr.Zero, out ids[i], 0, out found);
                SHCreateShellItemArrayFromIDLists((uint)ids.Length, ids, out items);
                var desktop = Desktop();
                desktop.SetSlideshow(items);
                desktop.SetSlideshowOptions(options, tick);
            } finally { foreach (var id in ids) Marshal.FreeCoTaskMem(id); }
        }
    }
}
'@
function Read-Walls {
    $pace = [Lumra.Walls]::Pace()
    [ordered]@{
        position = [Lumra.Walls]::Position()
        slides   = @([Lumra.Walls]::Slides())
        options  = $pace[0]
        tick     = $pace[1]
        monitors = @([Lumra.Walls]::Monitors() | ForEach-Object { [pscustomobject]@{ monitor = $_; picture = [Lumra.Walls]::Picture($_) } })
    }
}
function Save-LostPictures($walls) {
    $themes = Join-Path $env:APPDATA 'Microsoft\Windows\Themes'
    for ($i = 0; $i -lt $walls.monitors.Count; $i++) {
        $one = $walls.monitors[$i]
        if (-not $one.picture -or ((Test-Path -LiteralPath $one.picture) -and $one.picture -notlike "$themes\*")) { continue }
        $shown = "$themes\Transcoded_$($i.ToString('000'))", "$themes\TranscodedWallpaper" | Where-Object { Test-Path $_ } | Select-Object -First 1
        if ($shown) { $one.picture = Join-Path $Home2 "wallpaper-before-$i.jpg"; Copy-Item $shown $one.picture -Force }
    }
}
function Test-OurPicture($picture) { $picture -like "$Home2\folds-*.png" -or $picture -like "$Home2\dunes-*.png" }
function Restore-Walls($walls, [switch]$Always) {
    $now = @((Read-Walls).monitors); $ours = @($now | Where-Object { $Always -or (Test-OurPicture $_.picture) })
    if (-not $ours) { return }
    if ($ours.Count -eq $now.Count) { [Lumra.Walls]::Place($walls.position) }
    $slides = @($walls.slides | Where-Object { Test-Path -LiteralPath $_ })
    if ($slides -and $ours.Count -eq $now.Count) { [Lumra.Walls]::Play([string[]]$slides, $walls.options, $walls.tick); return }
    foreach ($one in $ours) {
        $was = @($walls.monitors | Where-Object { $_.monitor -eq $one.monitor }) + @($walls.monitors) | Select-Object -First 1
        [Lumra.Walls]::Show($one.monitor, [string]$was.picture)
    }
}
# Version 0.1.0 had another name. Its folder moves along with the settings, and what Windows knows about it goes.
# before.json moves too, so uninstall.ps1 still knows how Windows was before the first install.
function Move-Old {
    $old = Join-Path $env:USERPROFILE '.config\mac-shell'
    if (-not (Test-Path "$old\mac-shell.exe") -or (Test-Path "$Home2\config.toml")) { return }
    for ($i = 0; $i -lt 40 -and (Get-Process mac-shell -ErrorAction SilentlyContinue); $i++) {
        if ($i % 15 -eq 0) { & "$old\mac-shell.exe" quit }
        Start-Sleep -Milliseconds 200
    }
    if (Get-Process mac-shell -ErrorAction SilentlyContinue) { throw 'mac-shell is still running. Quit it in its menu and try again.' }
    if (Test-Path $Home2) { Remove-Item $Home2 }   # empty, or this ends here
    # Something may hold the folder for a moment after the program has ended. Move-Item would then take only some of the files; this takes all or none.
    for ($i = 1; Test-Path $old; $i++) {
        try { [IO.Directory]::Move($old, $Home2) } catch {
            if ($i -lt 40) { Start-Sleep -Milliseconds 500; continue }
            explorer.exe "$old\mac-shell.exe"
            throw "The folder $old is in use, so nothing was changed. Close what uses it and try again. ($_)"
        }
    }
    foreach ($f in 'view', 'sidebar') { if (Test-Path "$Home2\finder-$f.txt") { Move-Item "$Home2\finder-$f.txt" "$Home2\files-$f.txt" -Force } }
    foreach ($f in Get-ChildItem $Home2 -File | Where-Object { $_.Name -match '\.(toml|json|before)$|^(pins|folders|wallpapers|lock|files-sidebar)\.txt$' }) {
        $t = [IO.File]::ReadAllText($f.FullName)
        $n = $t.Replace('mac-shell:finder', 'lumra:files').Replace('mac-shell:', 'lumra:') -replace '(\.config[\\/]+)mac-shell(?=[\\/])', '${1}lumra' -replace '^# mac-shell settings', '# Lumra settings'
        if ($n -cne $t) { [IO.File]::WriteAllText($f.FullName, $n) }
    }
    foreach ($f in "$Home2\mac-shell.exe", "$Home2\mac-shell.ico", (Join-Path ([Environment]::GetFolderPath('Programs')) 'mac-shell.lnk')) { Remove-Item $f -ErrorAction SilentlyContinue }
    Remove-ItemProperty $RunKey 'mac-shell' -ErrorAction SilentlyContinue
    $w = Read-Value 'HKCU:\Control Panel\Desktop' 'WallPaper'
    if ($w -like "$old\*") { Set-Wallpaper ($Home2 + $w.Substring($old.Length)) }
    'Your settings came along from mac-shell, the earlier name.'
}
# What runs of Lumra for this user. Somebody else who is signed in may have a Lumra of their own.
function Get-Ours { $me = (Get-Process -Id $PID).SessionId; Get-Process lumra -ErrorAction SilentlyContinue | Where-Object SessionId -eq $me }
function Stop-Shell {
    if ((Get-Ours) -and (Test-Path $Exe)) {
        & $Exe quit
        for ($i = 0; $i -lt 30 -and (Get-Ours); $i++) { Start-Sleep -Milliseconds 200 }
    }
}
# Ends Lumra and all its windows for uninstalling, and tells whether that worked. Files goes on until it has copied everything.
function Stop-All {
    if (-not (Get-Ours)) { return $true }
    if (Test-Path $Exe) { & $Exe quit }
    for ($i = 0; $i -lt 60; $i++) {
        $p = @(Get-Ours); if (-not $p) { return $true }
        if ($i -eq 10) { foreach ($q in $p) { [void]$q.CloseMainWindow() } }   # a window that was open without the desktop
        Start-Sleep -Milliseconds 250
    }
    $false
}
# Tells how it went: in a window when the script has $Window, and otherwise in the terminal.
function Say($text, $icon) {
    if (-not $Window) { return $text }
    # Windows lets a hidden program like this one only come to the front after some input, so this presses a key that nothing uses.
    try {
        Add-Type -Namespace Lumra -Name Key -MemberDefinition '[DllImport("user32.dll")] public static extern void keybd_event(byte key, byte scan, uint flags, UIntPtr extra);'
        foreach ($up in 0, 2) { [Lumra.Key]::keybd_event(0xE8, 0, $up, [UIntPtr]::Zero) }
        Start-Sleep -Milliseconds 50
    } catch { }   # the message matters more
    Add-Type -AssemblyName System.Windows.Forms
    $top = [Enum]::ToObject([Windows.Forms.MessageBoxOptions], 0x50000)   # in front and above all windows, or nobody may see it
    [void][Windows.Forms.MessageBox]::Show($text, 'Lumra', 'OK', $icon, 'Button1', $top)
}
