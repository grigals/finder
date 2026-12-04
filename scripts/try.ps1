<#
Builds Swiftfind on this PC and starts it, so a change can be tried before CI runs or pictures are taken.

  scripts\try.ps1                 the files in this folder, as they are now
  scripts\try.ps1 some-branch     a branch from GitHub, built in a folder of its own beside this one, so the work in
                                  this folder is left alone
  scripts\try.ps1 -Check          also formatting, lints and tests, the same as CI

The new build takes over from the Swiftfind that is running. When you are done, quit it from the tray and start the
installed one again from the Start menu.

The build folder is tidied when it grows past -MaxGB (8 GB unless given).
#>
param(
    [Parameter(Position = 0)] [string]$Branch,
    [switch]$Check,
    [int]$MaxGB = 8
)
$ErrorActionPreference = "Stop"

$repo = Split-Path $PSScriptRoot -Parent
$app = Join-Path $repo "app"
$target = Join-Path $app "target"
$src = $app

function Step($what) { Write-Host "-- $what" -ForegroundColor Cyan }
function Run {
    & $args[0] $args[1..($args.Count - 1)]
    if ($LASTEXITCODE) { Write-Host "Failed: $($args -join ' ')" -ForegroundColor Red; exit $LASTEXITCODE }
}

if ($Branch) {
    $tree = "$repo-try"
    Step "Fetching $Branch"
    Run git -C $repo fetch --quiet origin $Branch
    # FETCH_HEAD belongs to this folder only, so the other folder is given the commit itself.
    $commit = git -C $repo rev-parse FETCH_HEAD
    if (Test-Path $tree) {
        Run git -C $tree checkout --quiet --force $commit
    } else {
        Run git -C $repo worktree add --quiet --detach $tree $commit
    }
    $src = Join-Path $tree "app"
    # This PC's own build settings and compiler are not in git; the other folder uses the ones here.
    $config = Join-Path $app ".cargo\config.toml"
    if (Test-Path $config) {
        New-Item -ItemType Directory -Force (Join-Path $src ".cargo") | Out-Null
        Copy-Item $config (Join-Path $src ".cargo\config.toml") -Force
    }
    $vendor = Join-Path $app "vendor"
    if ((Test-Path $vendor) -and -not (Test-Path (Join-Path $src "vendor"))) {
        New-Item -ItemType Junction -Path (Join-Path $src "vendor") -Target $vendor | Out-Null
    }
    # build.rs only finds the graphics library through vendor/. Cargo keeps what build.rs found last time, even when
    # vendor/ was missing then, so it is made to look again.
    (Get-Item (Join-Path $src "build.rs")).LastWriteTime = Get-Date
}

Push-Location $src
try {
    # Both folders share one build folder, so libraries are compiled once.
    $env:CARGO_TARGET_DIR = $target
    Step ("Trying " + (git log -1 --format="%h %s"))

    if ($Check) {
        Step "Formatting"; Run cargo fmt --check
        Step "Lints"; Run cargo clippy --locked --all-targets '--' -D warnings
        Step "Tests"; Run cargo test --locked
    }

    Step "Building"
    $timer = [Diagnostics.Stopwatch]::StartNew()
    Run cargo build --locked --bin swiftfind --bin sfind
    Step ("Built in {0:n0} s" -f $timer.Elapsed.TotalSeconds)
} finally {
    Pop-Location
}

# Incremental files and old copies of libraries pile up with every build. Past the limit, the parts that are cheapest
# to make again go first.
function SizeGB($path) {
    if (-not (Test-Path $path)) { return 0 }
    $bytes = (Get-ChildItem $path -Recurse -File -Force -ErrorAction SilentlyContinue | Measure-Object Length -Sum).Sum
    [math]::Round($bytes / 1GB, 1)
}
$size = SizeGB $target
if ($size -gt $MaxGB) {
    foreach ($part in "debug\incremental", "clippy", "release\incremental", "release\deps", "debug\deps") {
        $path = Join-Path $target $part
        if (Test-Path $path) { Remove-Item $path -Recurse -Force -ErrorAction SilentlyContinue }
        $size = SizeGB $target
        if ($size -le $MaxGB) { break }
    }
    Step "Build folder tidied, now $size GB"
} else {
    Step "Build folder $size GB"
}

Step "Starting"
Start-Process (Join-Path $target "debug\swiftfind.exe") -ArgumentList "--replace"
