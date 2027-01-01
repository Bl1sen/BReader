<#
Builds and tests BReader on this PC, packs the download, and publishes it as a release of the
repository on GitHub. The app finds its new versions there.

  .\scripts\release.ps1              Everything, then publish.
  .\scripts\release.ps1 -NoPublish   Build, test and pack only. The download is in target\dist.

Needs the Rust toolchain, JDK 17 or newer in C:\Program Files\Java, and the GitHub CLI signed in
with write access to the repository. Publishing needs a clean working tree on main: the release
is made from that commit, which is pushed first.
#>
param(
    [switch]$NoPublish,
    [string]$Repo = 'Bl1sen/BReader',
    [string]$Remote = 'breader'
)

$ErrorActionPreference = 'Continue'
$root = Split-Path $PSScriptRoot -Parent
Set-Location $root

function Write-Step([string]$name) {
    Write-Host ''
    Write-Host "== $name" -ForegroundColor Cyan
}

# Native programs report failure by their exit code, not by throwing.
function Invoke-Checked([string]$program, [string[]]$arguments) {
    & $program @arguments
    if ($LASTEXITCODE -ne 0) {
        throw "$program $($arguments -join ' ') failed with exit code $LASTEXITCODE"
    }
}

# The release is made from a commit, so everything in it must be committed.
if (-not $NoPublish) {
    $changed = git status --porcelain
    if ($changed) {
        throw "Commit or put away these changes first:`n$($changed -join "`n")"
    }
    $branch = git branch --show-current
    if ($branch -ne 'main') {
        throw "Releases are made from main, and this is $branch"
    }
}

# Java 17 is what extensions are built for; a newer one works too.
$jdk = @('C:\Program Files\Java\jdk-17', 'C:\Program Files\Java\jdk-21', $env:JAVA_HOME) |
    Where-Object { $_ -and (Test-Path (Join-Path $_ 'bin\jlink.exe')) } |
    Select-Object -First 1
if (-not $jdk) {
    throw 'No JDK with jlink was found. Install JDK 17 or newer'
}
$env:JAVA_HOME = $jdk

# Each release has a higher build number than the last, which the app compares with its own.
Write-Step 'Number this version'
$build = 1
$latest = gh release download --repo $Repo --pattern latest.json --output - 2>$null
if ($LASTEXITCODE -eq 0 -and $latest) {
    $build = [int](($latest | Out-String | ConvertFrom-Json).build) + 1
}
$cargo = Get-Content Cargo.toml | Where-Object { $_ -match '^version = "(.*)\.[^.]*"$' } |
    Select-Object -First 1
$null = $cargo -match '^version = "(.*)\.[^.]*"$'
$version = "$($Matches[1]).$build"
Write-Host "Version $version, build $build"

Write-Step 'Build and test the extension runner'
Push-Location runner
try {
    Invoke-Checked '.\gradlew.bat' @('--no-daemon', 'test', 'installDist')
} finally {
    Pop-Location
}

Write-Step 'Check the code'
Invoke-Checked 'cargo' @('clippy', '--locked', '--release', '--all-targets', '--', '-D', 'warnings')

Write-Step 'Test'
$env:MANGA_NEEDS_RUNNER = '1'
try {
    Invoke-Checked 'cargo' @('test', '--locked', '--release', '--no-fail-fast')
} finally {
    Remove-Item Env:MANGA_NEEDS_RUNNER
}

Write-Step 'Build the app'
$env:MANGA_BUILD = "$build"
$env:MANGA_DOWNLOADS = $Repo
try {
    Invoke-Checked 'cargo' @('build', '--locked', '--release')
} finally {
    Remove-Item Env:MANGA_BUILD, Env:MANGA_DOWNLOADS
}

# Java comes along, cut down to what extensions use, so that nobody has to install it.
Write-Step 'Put the download together'
$out = Join-Path $root 'target\dist'
$dist = Join-Path $out 'BReader'
if (Test-Path $out) {
    Remove-Item -Recurse -Force $out
}
New-Item -ItemType Directory -Force (Join-Path $dist 'runner') | Out-Null
Copy-Item 'target\release\breader.exe' (Join-Path $dist 'BReader.exe')
Copy-Item -Recurse 'runner\build\install\manga-runner\lib' (Join-Path $dist 'runner\lib')
Copy-Item 'runner\LICENSE', 'runner\LICENSE-injekt', 'runner\README.md' (Join-Path $dist 'runner')
$modules = 'java.base,java.desktop,java.instrument,java.logging,java.sql,java.xml,jdk.charsets,' +
    'jdk.crypto.ec,jdk.crypto.mscapi,jdk.localedata,jdk.unsupported'
Invoke-Checked (Join-Path $jdk 'bin\jlink.exe') @(
    '--output', (Join-Path $dist 'runner\jre'),
    '--add-modules', $modules,
    '--include-locales=en,ja,ko,zh,es,pt,fr,de,it,ru,id,vi,th,tr,ar,pl,uk',
    '--strip-debug', '--no-man-pages', '--no-header-files', '--compress=2'
)

Write-Step 'Try the runner with its own Java'
$data = Join-Path $out 'runner-data'
$env:MANGA_RUNNER_DATA = $data
try {
    $answer = '{"id":1,"op":"nothing"}' |
        & (Join-Path $dist 'runner\jre\bin\java.exe') -cp (Join-Path $dist 'runner\lib\*') yomi.host.MainKt
} finally {
    Remove-Item Env:MANGA_RUNNER_DATA
    Remove-Item -Recurse -Force $data -ErrorAction SilentlyContinue
}
if (-not ($answer -match 'unknown op')) {
    throw "The runner did not answer as it should: $answer"
}
Write-Host 'The runner answers.'

Write-Step 'Pack it'
$file = 'BReader.zip'
$zip = Join-Path $out $file
# Windows' own tar writes zip files. Entries are named without a leading "./".
Invoke-Checked "$env:SystemRoot\System32\tar.exe" @('-a', '-c', '-f', $zip, '-C', $dist, 'BReader.exe', 'runner')
$sum = (Get-FileHash -Algorithm SHA256 $zip).Hash.ToLower()
$note = Join-Path $out 'latest.json'
# The app looks for latest.json, and compares "build" with its own number.
$json = '{"build":' + $build + ',"version":"' + $version + '","file":"' + $file + '","sha256":"' + $sum + '"}'
[IO.File]::WriteAllText($note, $json + "`n")
Write-Host $json
Write-Host ("{0:N0} MB in {1}" -f ((Get-Item $zip).Length / 1MB), $zip)

if ($NoPublish) {
    Write-Host ''
    Write-Host 'Not published, as asked.' -ForegroundColor Yellow
    exit 0
}

Write-Step "Publish $version"
$null = gh release view "v$version" --repo $Repo 2>$null
if ($LASTEXITCODE -eq 0) {
    throw "Version $version is published already"
}
Invoke-Checked 'git' @('push', $Remote, 'main')
$commit = git rev-parse HEAD
$notes = "Download $file, unzip all of it, and start BReader.exe. Later versions arrive by themselves."
Invoke-Checked 'gh' @('release', 'create', "v$version", $zip, $note, '--repo', $Repo,
    '--target', $commit, '--title', "BReader $version", '--notes', $notes, '--latest')
Write-Host ''
Write-Host "Published https://github.com/$Repo/releases/tag/v$version" -ForegroundColor Green
