$ErrorActionPreference = 'Stop'
$dir = Join-Path ([IO.Path]::GetTempPath()) "lumra-sync-$(Get-Date -Format yyyyMMddHHmmss)"; New-Item -ItemType Directory $dir | Out-Null
$script:bad = 0
function Check($name, $ok, $more = '') { if (-not $ok) { $script:bad++ }; "{0}  {1}  {2}" -f ($(if ($ok) { 'PASS' } else { 'FAIL' })), $name, $more }
function In($where) { $ErrorActionPreference = 'Continue'; $out = & git.exe -C "$dir\$where" -c user.name=test -c user.email=test@example.com @args 2>&1 | ForEach-Object { "$_" }; if ($LASTEXITCODE) { throw "git $($args -join ' '): $out" }; $out }
function Save($where, $file, $text, $note) { [IO.File]::WriteAllText("$dir\$where\$file", $text); $null = In $where add -A; $null = In $where commit -q -m $note }
function Sync { $ErrorActionPreference = 'Continue'; $env:GIT_AUTHOR_NAME = $env:GIT_COMMITTER_NAME = 'test'; $env:GIT_AUTHOR_EMAIL = $env:GIT_COMMITTER_EMAIL = 'test@example.com'; $out = & (Get-Process -Id $PID).Path -NoProfile -ExecutionPolicy Bypass -File "$PSScriptRoot\sync.ps1" -Repo "$dir\ours" -From "$dir\theirs" @args 2>&1 | ForEach-Object { "$_" }; $script:code = $LASTEXITCODE; $out -join "`n" }
function State { (In ours rev-parse HEAD main) -join ' ' }
try {
    New-Item -ItemType Directory "$dir\theirs" | Out-Null; $null = In theirs init -q -b main
    Save theirs dock.txt "one`ntwo`nthree`n" 'the first state'
    $null = & git.exe clone -q "$dir\theirs" "$dir\ours" 2>&1; $null = In ours switch -q -c feat/mine
    Save ours ours.txt "ours`n" 'something of our own'
    $said = Sync; Check 'says when there is nothing new' ($code -eq 0 -and $said -like 'Nothing new*') $said

    Save theirs new.txt "new`n" 'a new thing of theirs'
    $was = State; $said = Sync
    Check 'names what is new' ($code -eq 0 -and $said -like '*1 new in the original*a new thing of theirs*')
    Check 'sees that it fits' ($said -like '*without a conflict*')
    Check 'changes nothing without -Merge' ($was -eq (State) -and @(In ours branch --format '%(refname:short)').Count -eq 2)
    [IO.File]::WriteAllText("$dir\ours\ours.txt", "not committed`n"); $said = Sync -Merge
    Check 'stops when something is not committed' ($code -ne 0 -and $said -like '*not committed yet*' -and $was -eq (State))
    $null = In ours checkout -q -- ours.txt; $mine = In ours rev-parse feat/mine; $said = Sync -Merge
    Check 'merges on a new branch' ($code -eq 0 -and (In ours branch --show-current) -like 'sync/original-*' -and (Test-Path "$dir\ours\new.txt") -and (Test-Path "$dir\ours\ours.txt"))
    Check 'and leaves the other branches alone' ($mine -eq (In ours rev-parse feat/mine) -and $was.Split(' ')[1] -eq (In ours rev-parse main))
    $said = Sync; Check 'then there is nothing new any more' ($said -like 'Nothing new*')

    $null = In theirs switch -q -c side; $null = In theirs commit -q --allow-empty -m 'aside'; $null = In theirs switch -q main
    $null = In theirs merge -q --no-ff --no-commit side; Save theirs joined.txt "joined`n" 'joined by hand'
    $null = In ours fetch -q origin side; $null = In ours merge -q -m 'took the side' FETCH_HEAD
    $said = Sync; Check 'sees what only a merge of theirs brings' ($said -like '*1 new in the original*joined by hand*') $said
    $null = Sync -Merge; Check 'and brings it in' (Test-Path "$dir\ours\joined.txt")

    Save ours dock.txt "one`nour two`nthree`n" 'we change the second line'; Save theirs dock.txt "one`ntheir two`nthree`n" 'they change the second line'
    $from = In ours branch --show-current; $said = Sync
    Check 'names the file that both changed' ($code -eq 0 -and $said -like '*Both sides changed the same lines in 1*dock.txt*')
    $said = Sync -Merge
    Check 'and stops there for a decision' ($code -eq 1 -and $said -like '*need a decision*dock.txt*' -and (In ours diff --name-only --diff-filter=U) -eq 'dock.txt')
    $null = In ours merge --abort; $null = In ours switch -q $from
    Check 'giving up brings everything back' ((Get-Content "$dir\ours\dock.txt") -join "|" -eq "one|our two|three")
    Check 'nothing was sent to the original' ((In theirs log --format=%s) -join '|' -eq 'they change the second line|joined by hand|aside|a new thing of theirs|the first state')
} finally { if ($dir -like '*\lumra-sync-*') { Remove-Item $dir -Recurse -Force -ErrorAction SilentlyContinue } }
if ($script:bad) { "$script:bad check(s) failed"; exit 1 } else { 'all checks passed' }
