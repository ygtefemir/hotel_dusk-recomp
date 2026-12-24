# Makes the zip for players: target\package\hotel-dusk-<version>-windows-x64.zip
# Nothing in it comes from the ROM. The program is built without the folder
# generated\, and every player translates the game on their own PC.
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot
$out = "$root\target\package"
$downloads = "$out\downloads"
$target = 'x86_64-pc-windows-msvc'
$cache = "$(if ($env:CARGO_HOME) { $env:CARGO_HOME } else { "$env:USERPROFILE\.cargo" })\registry\src\*"
$cargo = @('--manifest-path', "$root\Cargo.toml")

# A file from the web, only if it is exactly the known one
function Get-Known($url, $sha256) {
    $file = Join-Path $downloads (Split-Path $url -Leaf)
    if (-not (Test-Path $file)) { Invoke-WebRequest $url -OutFile $file -UseBasicParsing }
    if ((Get-FileHash $file -Algorithm SHA256).Hash -ne $sha256) { throw "$file is not the expected file" }
    $file
}

# The licences of all libraries that are inside of the program
function Write-Licences($file) {
    $lines = cargo tree @cargo -p hd-runtime --features package -e normal --target $target --prefix none -f '{p}|{l}|{r}'
    if ($LASTEXITCODE) { throw 'cargo does not know the libraries' }
    $text = foreach ($line in $lines | ForEach-Object { $_ -replace ' \(\*\)$' } | Sort-Object -Unique) {
        $package, $licence, $repository = $line.Split('|')
        $name, $version = $package.Split(' ')[0, 1]
        # Our own ones are not in there
        $dir = Get-Item "$cache\$name-$($version.TrimStart('v'))" -ErrorAction SilentlyContinue
        if (-not $dir) { continue }
        '=' * 78; "$name $version  ($licence)  $repository"; ''
        # Fonts have their licences next to them
        Get-ChildItem $dir -Recurse -File | Where-Object { $_.Name -match '^(LICEN[SC]E|COPYING|NOTICE|OFL|UFL)' } |
            ForEach-Object { "--- $($_.Name)"; [IO.File]::ReadAllText($_.FullName); '' }
    }
    $note = 'Libraries without a text of their own here are used under the Apache License 2.0, whose text is with many others.'
    [IO.File]::WriteAllLines($file, [string[]](@($note, '') + $text))
}

# With the C runtime inside, which not every PC has. The paths of this PC, which
# are in the messages of panics, are nobody's business
# (the last rule that fits a path counts)
$flags = '-Ctarget-feature=+crt-static', '-Clink-arg=/PDBALTPATH:%_PDB%',
    "--remap-path-prefix=$env:USERPROFILE=home", "--remap-path-prefix=$root=hotel-dusk"
$env:CARGO_ENCODED_RUSTFLAGS = $flags -join [char]0x1F
cargo build --release @cargo -p hd-runtime --features package --target $target
if ($LASTEXITCODE) { throw 'the program could not be built' }
Remove-Item Env:CARGO_ENCODED_RUSTFLAGS
$program = "$root\target\$target\release\hd-runtime.exe"
if ([Text.Encoding]::ASCII.GetString([IO.File]::ReadAllBytes($program)).Contains("\$env:USERNAME\")) { throw 'a path of this PC is in the program' }
$version = [regex]::Match([IO.File]::ReadAllText("$root\Cargo.toml"), '(?m)^version = "(.+?)"').Groups[1].Value
$name = "hotel-dusk-$version-windows-x64"
$dir = "$out\$name"

New-Item -ItemType Directory -Force $downloads | Out-Null
$tinycc = 'https://download.savannah.gnu.org/releases/tinycc'
$compiler = Get-Known "$tinycc/tcc-0.9.27-win64-bin.zip" '34a721949a2583fdff725312da092fa0f5f1f284b702e6f811c6954714faabb2'
$source = Get-Known "$tinycc/tcc-0.9.27.tar.bz2" 'de23af78fca90ce32dff2dd45b3432b2334740bb9bb7b05bf60fdbfc396ceb9c'

if (Test-Path $dir) { Remove-Item -Recurse -Force $dir }
New-Item -ItemType Directory "$dir\licenses" | Out-Null
Copy-Item $program "$dir\HotelDusk.exe"
Copy-Item "$PSScriptRoot\package\*" $dir

# The zip has everything in a folder tcc
Expand-Archive $compiler $dir
'doc', 'examples', 'libtcc', 'i386-win32-tcc.exe' | ForEach-Object { Remove-Item -Recurse -Force "$dir\tcc\$_" }
# Its licence wants the source code to come along
Copy-Item $source "$dir\licenses"
& "$env:SystemRoot\System32\tar.exe" -xf $source -C "$dir\licenses" --strip-components 1 tcc-0.9.27/COPYING
if ($LASTEXITCODE) { throw 'the licence of TinyCC could not be unpacked' }
Rename-Item "$dir\licenses\COPYING" 'TinyCC (LGPL 2.1).txt'
Copy-Item "$root\crates\hd-runtime\src\anime4k\LICENSE" "$dir\licenses\Anime4K (MIT).txt"
Write-Licences "$dir\licenses\Rust libraries.txt"

# Not Compress-Archive, which writes paths that only Windows understands
if (Test-Path "$dir.zip") { Remove-Item "$dir.zip" }
Push-Location $dir
& "$env:SystemRoot\System32\tar.exe" -a -cf "$dir.zip" *
Pop-Location
if ($LASTEXITCODE) { throw 'the zip could not be written' }
Get-Item "$dir.zip" | Select-Object FullName, Length
