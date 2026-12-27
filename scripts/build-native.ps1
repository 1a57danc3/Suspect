# SPDX-License-Identifier: GPL-3.0-or-later
# Builds Suspect Native: Darner (git.gtahub.st/TrustNo1/Darner, GPL-3.0-or-later) with Suspect's identity (its
# name, icon, colours and texts: native\identity.patch, put on a release tag of Darner's and committed), into dist\native\v<version>\Suspect-Native-<version>.exe with
# SHA256SUMS.txt, build-info.json, SOURCE.txt and Darner's licence and credits. First `native\` (the game's Windows
# program's parts), then the program with those parts and Microsoft's Direct3D runtime inside (its apps\darner\build.rs).
# Nothing of a game goes in: Darner makes that on the player's PC. That is also why this build carries no list of the
# game's pipelines (DARNER_NATIVE_LIST), which Darner's own releases do: such a list is made from the game. Without it
# the first session compiles its draw pipelines while playing, and the start after it prepares them once.
#
# -Source   the checkout of Darner: a release tag with our commits on it, and nothing uncommitted. To make one:
#           git clone --branch <tag> https://git.gtahub.st/TrustNo1/Darner; git am <this repository>\native\identity.patch
# -Version  Suspect Native's own number (3.0.0), the one the player reads. Darner's tag stays in build-info.json,
#           SOURCE.txt and the notices, as where it comes from. Every one that is published has a number of its own.
# -D3D12    a folder with Microsoft's D3D12Core.dll (Agility SDK, the version Darner's parts.rs asks for) and, for a
#           release, its microsoft-d3d12-license.txt.
# -Release  our release the file is published in (v3.0.0): with it, launcher\src-tauri\native-release.json is written,
#           which the launcher built afterwards downloads Native by.
# -Label    a name for a build that is only a test: it goes into dist\native\v<version>-<label>\ and leaves dist\native\v<version>\
#           as it is. Not with -Release.
param(
    [Parameter(Mandatory)][string]$Source,
    [Parameter(Mandatory)][ValidatePattern('^[0-9]+\.[0-9]+\.[0-9]+$')][string]$Version,
    [Parameter(Mandatory)][string]$D3D12,
    [ValidatePattern('^(v[0-9][A-Za-z0-9.-]*)?$')][string]$Release,
    [ValidatePattern('^[A-Za-z0-9.-]*$')][string]$Label
)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
if ($Label -and $Release) { throw 'a build with -Label is a test: it is not the one a release names' }
$repo = Split-Path -Parent $PSScriptRoot
$Source = (Resolve-Path -LiteralPath $Source).Path
if (-not (Test-Path -LiteralPath (Join-Path $D3D12 'D3D12Core.dll'))) { throw "no D3D12Core.dll in $D3D12" }
$tag = "$(& git -C $Source describe --tags --abbrev=0 HEAD)".Trim()
if ($LASTEXITCODE -or $tag -notmatch '^v\d{4}\.\d{2}\.\d{2}\.\d{2}$') { throw "the checkout of Darner is not on a release tag ($tag)" }
# (native\target is what the build below leaves: Darner's .gitignore only names the other one.)
if (@(& git -C $Source status --porcelain | Where-Object { $_ -ne '?? native/target/' }).Count) { throw 'the checkout has uncommitted changes: the source that goes with the program is what is committed' }
# The icon comes with the second of the patch's commits, the About page's last words with the seventh, and
# the last one takes Darner's name out of the online page.
if (-not (Test-Path -LiteralPath (Join-Path $Source 'apps\darner\victory-suspect.ico')) -or
    -not (Select-String -LiteralPath (Join-Path $Source 'native\crates\darner-pc\src\panels\f1\studio.rs') -SimpleMatch 'row("SUSPECT NATIVE"' -CaseSensitive -Quiet) -or
    (Select-String -LiteralPath (Join-Path $Source 'locales\en.json') -SimpleMatch 'Darner' -CaseSensitive -Quiet)) { throw 'the checkout has not the whole identity of ours: native\identity.patch is not on it' }
$commit = (& git -C $Source rev-parse "$tag^{commit}").Trim()
$head = (& git -C $Source rev-parse HEAD).Trim()
$saved = @{ N = $env:DARNER_NATIVE_DIR; D = $env:DARNER_D3D12_DIR; B = $env:DARNER_BUILD; I = $env:DARNER_BUILD_ID; L = $env:DARNER_NATIVE_LIST; E = $env:DARNER_EMBED_DLSS5; W = $env:DARNER_EMBED_LATEWARP; F = $env:CARGO_ENCODED_RUSTFLAGS; R = $env:RUSTFLAGS }
# Built from a drive letter that stands for the checkout while this runs: Darner's code keeps the folder it was built in
# (CARGO_MANIFEST_DIR) and Opus's C code its own (__FILE__), and no flag below changes those two. Darner looks for that
# folder on the player's PC too: first the letters that are seldom a network drive, which may be slow to answer.
$letter = [char[]]'QOJKLRUVWTIGHMNPSXYZ' | Where-Object { -not [IO.Directory]::Exists("${_}:\") } | Select-Object -First 1
if (-not $letter) { throw 'no free drive letter to build from' }
$root = "${letter}:\"
try {
    & subst "${letter}:" $Source
    if ($LASTEXITCODE) { throw "subst ${letter}: failed ($LASTEXITCODE)" }
    # No folder of this PC in the program, as build-engine.ps1 and build-launcher.ps1 do (Darner's own .cargo\config.toml
    # sets no flags of its own that these would replace).
    $home_ = [Environment]::GetFolderPath('UserProfile')
    $cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $home_ '.cargo' }
    $rustHome = if ($env:RUSTUP_HOME) { $env:RUSTUP_HOME } else { Join-Path $home_ '.rustup' }
    $env:RUSTFLAGS = $null
    $env:CARGO_ENCODED_RUSTFLAGS = @("--remap-path-prefix=$Source=/source/darner", "--remap-path-prefix=$root=/source/darner", "--remap-path-prefix=$cargoHome=/cargo", "--remap-path-prefix=$rustHome=/rustup", '-C', 'link-arg=/PDBALTPATH:%_PDB%') -join [char]0x1f
    # (NVIDIA's files are never carried: the player's own, or the fetch they ask for.)
    $env:DARNER_EMBED_DLSS5 = $null; $env:DARNER_EMBED_LATEWARP = $null; $env:DARNER_NATIVE_LIST = $null
    # (What the game's program says it is: in its log, and in F1 where it says its version. Without it: "dev".)
    $env:DARNER_BUILD_ID = $Version
    Push-Location -LiteralPath "${root}native"
    try {
        & cargo build --release --locked -p darner-native
        if ($LASTEXITCODE) { throw "cargo build of native failed ($LASTEXITCODE)" }
    } finally { Pop-Location }
    $env:DARNER_NATIVE_DIR = Join-Path $Source 'native\target\release'
    $env:DARNER_D3D12_DIR = (Resolve-Path -LiteralPath $D3D12).Path
    $env:DARNER_BUILD = $Version
    Push-Location -LiteralPath $root
    try {
        & cargo build --release --locked -p darner
        if ($LASTEXITCODE) { throw "cargo build of darner failed ($LASTEXITCODE)" }
    } finally { Pop-Location }
} finally {
    if ([IO.Directory]::Exists($root)) { & subst "${letter}:" /d }
    $env:DARNER_NATIVE_DIR = $saved.N; $env:DARNER_D3D12_DIR = $saved.D; $env:DARNER_BUILD = $saved.B; $env:DARNER_BUILD_ID = $saved.I; $env:DARNER_NATIVE_LIST = $saved.L; $env:DARNER_EMBED_DLSS5 = $saved.E; $env:DARNER_EMBED_LATEWARP = $saved.W
    $env:CARGO_ENCODED_RUSTFLAGS = $saved.F; $env:RUSTFLAGS = $saved.R
}
$out = Join-Path $repo ("dist\native\v$Version" + $(if ($Label) { "-$Label" }))
New-Item -ItemType Directory -Force (Join-Path $out 'licenses') | Out-Null
$name = "Suspect-Native-$version.exe"
$exe = Join-Path $out $name
Copy-Item -LiteralPath (Join-Path $Source 'target\release\darner.exe') -Destination $exe -Force
# Darner's own papers, and those of what is compiled into the program with a licence of its own (Menyoo DX12's part of
# the online play, D3D12 Memory Allocator, NVIDIA Image Scaling, libdeflate, Opus, Hustler, the panels' typeface Inter). One that is gone stops the build.
$papers = 'LICENSE', 'NOTICE.md', 'CREDITS.md', 'THIRD-PARTY-NOTICES.md', 'native\LICENSE', 'native\truekeys\LICENSE', 'native\truekeys\THIRD-PARTY.md',
    'crates\darner-coop\LICENSE-MIT', 'crates\darner-gpu\d3d12ma\LICENSE.txt', 'crates\darner-gpu\d3d12ma\NOTICES.txt',
    'native\crates\darner-pc\shaders\nis\LICENSE.txt', 'native\third-party\libdeflate-1.27\COPYING', 'native\third-party\opus-1.5.2\COPYING',
    'assets\fonts\Inter-LICENSE.txt'
foreach ($paper in $papers) {
    $from = Join-Path $Source $paper
    if (-not (Test-Path -LiteralPath $from)) { throw "the checkout has no ${paper}: the release would go without it" }
    Copy-Item -LiteralPath $from -Destination (Join-Path $out "licenses\$($paper -replace '[\\/]', '-')") -Force
}
$terms = Join-Path $D3D12 'microsoft-d3d12-license.txt'
if (Test-Path -LiteralPath $terms) { Copy-Item -LiteralPath $terms -Destination (Join-Path $out 'licenses') -Force }
# And those of the Rust libraries in it, by crate-licenses.py: it stops at one without its text.
$python = @'
import importlib.util, pathlib, sys
repo, source, out = map(pathlib.Path, sys.argv[1:])
spec = importlib.util.spec_from_file_location("licences", repo / "scripts" / "crate-licenses.py")
licences = importlib.util.module_from_spec(spec)
spec.loader.exec_module(licences)
licences.PROGRAMS = [
    ("Suspect Native, the program", str(source / "Cargo.toml"), "darner", [], "crates-native.txt"),
    ("Suspect Native, the game's Windows program inside it", str(source / "native" / "Cargo.toml"), "darner-native", [], "crates-native-game.txt"),
]
sys.argv = ["crate-licenses.py", str(repo), str(out)]
licences.main()
# Some of Darner's own crates are MIT, or GPL-3.0-only.
for program in licences.PROGRAMS:
    file = out / program[4]
    text = file.read_bytes().replace(b"are GPL-3.0-or-later: see LICENSE and NOTICE.md.", b"are Darner's: their licences are in files of their own, in this folder.")
    file.write_bytes(text)
'@
& python -I -W ignore -c $python $repo $Source (Join-Path $out 'licenses')
if ($LASTEXITCODE) { throw "crate-licenses.py failed ($LASTEXITCODE)" }
$sha = (Get-FileHash -LiteralPath $exe -Algorithm SHA256).Hash.ToLowerInvariant()
$size = (Get-Item -LiteralPath $exe).Length
# The source of that very program (GPL-3.0, section 6): Darner's at the tag, with our changes.
$sourceName = "Suspect-Native-$version-source.zip"
& git -C $Source -c core.autocrlf=false archive --format=zip "--prefix=Suspect-Native-$version-source/" -o (Join-Path $out $sourceName) HEAD
if ($LASTEXITCODE) { throw "git archive of Darner failed ($LASTEXITCODE)" }
$sourceSha = (Get-FileHash -LiteralPath (Join-Path $out $sourceName) -Algorithm SHA256).Hash.ToLowerInvariant()
[IO.File]::WriteAllText((Join-Path $out 'SHA256SUMS.txt'), "$sha  $name`n$sourceSha  $sourceName`n")
# (The script that made the program belongs to its source too: it is not in Darner's tree. Among the licences, which is
# where package-release.ps1 takes them and SOURCE.txt from.)
Copy-Item -LiteralPath $PSCommandPath -Destination (Join-Path $out 'licenses\build-native.ps1') -Force
[IO.File]::WriteAllText((Join-Path $out 'SOURCE.txt'), "SUSPECT NATIVE $version, a program of Suspect, is a modified version of Darner $tag (commit $commit, https://git.gtahub.st/TrustNo1/Darner), by TrustNo1 and the Darner contributors, GPL-3.0-or-later.`nModified by the Suspect project, which is not Darner's: its names (program, windows, logs, texts), the look of its windows and menus, its icon and version resource; its version number, which is Suspect's own; a start without its own window for Suspect's launcher; no question to Darner's site about new versions; its list of folders and its achievements kept under the folder DARNER_HOME names; mods see their host as darner.exe, as they did; with DARNER_MODS_DIR set, those in %LOCALAPPDATA%\darner\mods are not loaded. NOTICE.md, among the licences that come with this file, says so with the date.`nIts complete source, with those changes, comes with this release: $sourceName (commit $head of the checkout: Darner $tag with native\identity.patch of https://github.com/DKSus17/Suspect on it). build-native.ps1, among those licences too, built it: cargo build --release --locked, first in native\, then of the program, with DARNER_BUILD and DARNER_BUILD_ID set to $Version and Microsoft's D3D12Core.dll from the Agility SDK.`n")
$info = [ordered]@{ project = 'suspect-native'; darner = $tag; commit = $commit; head = $head; version = $version; size = $size; sha256 = $sha; built = [DateTime]::UtcNow.ToString('yyyy-MM-ddTHH:mm:ssZ') }
[IO.File]::WriteAllText((Join-Path $out 'build-info.json'), ($info | ConvertTo-Json))
if ($Release) {
    $pin = [ordered]@{ tag = "v$Version"; version = $version; url = "https://github.com/DKSus17/Suspect/releases/download/$Release/$name"; size = $size; sha256 = $sha; min_launcher = '3.0.0' }
    [IO.File]::WriteAllText((Join-Path $repo 'launcher\src-tauri\native-release.json'), (($pin | ConvertTo-Json) + "`n"))
}
Write-Output "NATIVE=$exe"
Write-Output "SHA256=$sha"
