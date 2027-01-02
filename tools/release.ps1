# Builds the files for a release into target\dist: two zips and their checksums. The version comes from Cargo.toml, and both
# programs have to have the same one. The programs do not say where on this PC they were built.
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path "$PSScriptRoot\..").Path; $out = "$root\target\dist"
$v = foreach ($f in "$root\Cargo.toml", "$root\signin\Cargo.toml") { [regex]::Match((Get-Content $f -Raw), '(?m)^version = "([^"]+)"').Groups[1].Value }
if ($v[0] -ne $v[1]) { throw "Two versions: $($v -join ' and ')" } else { $v = $v[0] }
$cargo = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { "$env:USERPROFILE\.cargo" }; $rustup = if ($env:RUSTUP_HOME) { $env:RUSTUP_HOME } else { "$env:USERPROFILE\.rustup" }
$before = $env:CARGO_ENCODED_RUSTFLAGS
$env:CARGO_ENCODED_RUSTFLAGS = @('-C', 'target-feature=+crt-static', "--remap-path-prefix=$cargo=cargo", "--remap-path-prefix=$rustup=rustup", "--remap-path-prefix=$root=lumra") -join [char]0x1f
try { foreach ($d in $root, "$root\signin") { Push-Location $d; try { cargo build --release --target-dir "$root\target\release-build"; if ($LASTEXITCODE) { throw "The build in $d failed" } } finally { Pop-Location } } } finally { $env:CARGO_ENCODED_RUSTFLAGS = $before }
$built = "$root\target\release-build\release"
foreach ($f in 'lumra.exe', 'signin.exe', 'lumra_signin.dll') {
    $text = [Text.Encoding]::GetEncoding(28591).GetString([IO.File]::ReadAllBytes("$built\$f"))
    foreach ($word in $env:USERPROFILE, "Users\$env:USERNAME", $root) { if ($text.IndexOf($word, [StringComparison]::OrdinalIgnoreCase) -ge 0) { throw "$f says where it was built: $word" } }
}
if (Test-Path $out) { Remove-Item $out -Recurse }
function Pack($name, $files) { # path in the zip = file
    $dir = "$out\$name-$v"
    foreach ($k in $files.Keys) { New-Item -ItemType Directory -Force (Split-Path "$dir\$k") | Out-Null; Copy-Item $files[$k] "$dir\$k" }
    Compress-Archive $dir "$dir-x64.zip"
}
$both = [ordered]@{ 'LICENSE.txt' = "$root\LICENSE"; 'THIRD-PARTY.txt' = "$root\THIRD-PARTY.txt" }
$desk = [ordered]@{ 'lumra.exe' = "$built\lumra.exe"; 'README.md' = "$root\README.md" }
foreach ($f in 'Install.cmd', 'Uninstall.cmd', 'install.ps1', 'uninstall.ps1') { $desk[$f] = "$root\$f" }
foreach ($f in 'folds-dark.png', 'folds-light.png', 'Inter.ttf', 'Inter-LICENSE.txt', 'lumra.ico') { $desk["assets\$f"] = "$root\assets\$f" }
foreach ($f in 'common.ps1', 'start-menu.ps1', 'lock-screen.ps1', 'start-sooner.ps1', 'preview-open-with.ps1') { $desk["tools\$f"] = "$root\tools\$f" }
Pack 'lumra' ($desk + $both)
Pack 'lumra-signin' ([ordered]@{ 'signin.exe' = "$built\signin.exe"; 'lumra_signin.dll' = "$built\lumra_signin.dll"; 'README.md' = "$root\signin\README.md"; 'Inter.ttf' = "$root\assets\Inter.ttf"; 'Inter-LICENSE.txt' = "$root\assets\Inter-LICENSE.txt" } + $both)
$sums = Get-ChildItem $out -Filter *.zip | ForEach-Object { "$((Get-FileHash $_.FullName).Hash.ToLower())  $($_.Name)`n" }
Set-Content "$out\SHA256SUMS.txt" (-join $sums) -NoNewline   # plain line ends, so sha256sum -c can read it
Get-ChildItem $out -File | Select-Object Name, @{ n = 'KB'; e = { [math]::Round($_.Length / 1KB) } }
