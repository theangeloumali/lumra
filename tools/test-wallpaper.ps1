$ErrorActionPreference = 'Stop'
. "$PSScriptRoot\common.ps1"
$mine = Read-Walls
$Home2 = Join-Path ([IO.Path]::GetTempPath()) "lumra-wallpaper-$PID"; New-Item -ItemType Directory $Home2 | Out-Null
$Before = Join-Path $Home2 'before.json'
$web = Join-Path $env:WINDIR 'Web\Wallpaper'
$pictures = @(Get-ChildItem $web -Recurse -Filter *.jpg | Select-Object -First 4 | ForEach-Object FullName)
Copy-Item "$PSScriptRoot\..\assets\folds-dark.png" $Home2
$failed = 0
function Describe($walls) { if ($walls.slides) { "slideshow $($walls.slides -join ', ') $($walls.options) $($walls.tick) $($walls.position)" } else { "pictures $(@($walls.monitors | ForEach-Object picture) -join ', ') $($walls.position)" } }
function Wait-For($what) { for ($i = 0; $i -lt 50 -and -not (& $what); $i++) { Start-Sleep -Milliseconds 100 } }
function Install-AndRemove {
    Start-Sleep 3
    $walls = Read-Walls; Save-LostPictures $walls
    Save-Before ([ordered]@{ walls = $walls; values = @() })
    Set-Wallpaper "$Home2\folds-dark.png"
    Wait-For { -not (@((Read-Walls).monitors) | Where-Object { -not (Test-OurPicture $_.picture) }) }
    if (-not (Test-OurPicture @((Read-Walls).monitors)[0].picture)) { throw 'the wallpaper of Lumra did not appear' }
    $saved = (Get-Content $Before -Raw | ConvertFrom-Json).walls
    Restore-Walls $saved
    Wait-For { (Describe (Read-Walls)) -eq (Describe $saved) }
    $saved
}
function Check($what, $ok, $more) { if (-not $ok) { $script:failed++ }; "$(if ($ok) { 'PASS' } else { 'FAIL' })  $what  $more" }
try {
    $folder = Split-Path $pictures[0]
    [Lumra.Walls]::Play(@($folder), 1, 600000)
    Wait-For { @((Read-Walls).monitors)[0].picture -like "$folder\*" }
    $was = Describe (Read-Walls); [void](Install-AndRemove); $is = Describe (Read-Walls)
    Check 'a slideshow goes on' ($was -like 'slideshow*' -and $was -eq $is) "$was / $is"

    $i = 0; foreach ($m in @((Read-Walls).monitors)) { [Lumra.Walls]::Show($m.monitor, $pictures[$i++ % $pictures.Count]) }
    $was = Describe (Read-Walls); [void](Install-AndRemove); $is = Describe (Read-Walls)
    Check 'every screen gets its own picture back' ($was -like 'pictures*' -and $was -eq $is) "$was / $is"

    $gone = Join-Path $Home2 'gone.jpg'; Copy-Item $pictures[0] $gone; Start-Sleep 3; Set-Wallpaper $gone
    Wait-For { @((Read-Walls).monitors)[0].picture -eq $gone }; Start-Sleep 1; $shown = @((Read-Walls).monitors)[0].picture; Remove-Item $gone
    [void](Install-AndRemove); $is = @((Read-Walls).monitors)[0].picture
    Check 'a picture whose file is gone comes back as well' ($shown -eq $gone -and $is -eq "$Home2\wallpaper-before-0.jpg" -and (Get-Item $is).Length -gt 10000) "$shown / $is"
} finally {
    Restore-Walls $mine -Always; Start-Sleep 2
    Remove-Item $Home2 -Recurse -Force
}
Check 'your own wallpaper is back' ((Describe (Read-Walls)) -eq (Describe $mine)) (Describe $mine)
exit $failed
