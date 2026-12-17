# Downloads the data assets the Prose Sound Deck needs into ./assets (git-ignored).
# CMUdict: BSD-style licence (see assets/LICENSE-cmudict after download).
# Brysbaert et al. (2014) concreteness ratings: research data set, downloaded for local use only.
# It is NOT redistributed by this repository. Check its terms before bundling it anywhere.
#
# -Treebank also fetches UD English-EWT (CC BY-SA 4.0, about 19 MB) into assets/ud-ewt and
# trains the default POS model, assets/pos.bin.
# -Fiction (implies -Treebank) also fetches UD English-GUM (about 27 MB, includes fiction) and
# UD English-LinES (about 7 MB, mostly literature) and trains a second model on all three,
# assets/pos-fiction.bin, which tags fiction better. GUM and LinES are CC BY-NC-SA 4.0, so that
# model is for non-commercial use: deck uses it only when asked (deck --pos-model ...).
# Everything stays local: the models derive from share-alike data, so they are not committed
# or redistributed.
#
# Every file is pinned to a commit and checked against a SHA-256 sum (new and already present),
# so a scored result can be reproduced and a truncated file is never accepted; downloads go to a
# fresh temporary file and are renamed only once complete and checked.
param([string]$Dest = (Join-Path $PSScriptRoot "..\assets"), [switch]$Treebank, [switch]$Fiction)

$ErrorActionPreference = "Stop"
# Absolute, so the trainer finds it from the repo root.
$Dest = [IO.Path]::GetFullPath([IO.Path]::Combine((Get-Location).Path, $Dest)).TrimEnd('\', '/')

# Inside the repository only the ignored assets folder may hold the data and models.
$repo = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
$assets = Join-Path $repo "assets"
$sep = [IO.Path]::DirectorySeparatorChar
if (($Dest + $sep).StartsWith($repo + $sep, [StringComparison]::OrdinalIgnoreCase) -and
    -not ($Dest + $sep).StartsWith($assets + $sep, [StringComparison]::OrdinalIgnoreCase)) {
    throw "-Dest $Dest is inside the repository but not under assets\, which is the only ignored data folder"
}
New-Item -ItemType Directory -Force $Dest | Out-Null

# Download $Url to $Target through a temporary file of its own; the file (new or already
# present) must match $Sha256.
function Get-Asset([string]$Url, [string]$Target, [string]$Sha256) {
    $name = Split-Path $Target -Leaf
    if (Test-Path -LiteralPath $Target) {
        if ((Get-FileHash -LiteralPath $Target -Algorithm SHA256).Hash -eq $Sha256) {
            Write-Host "exists  $name"; return
        }
        throw "$Target does not match its expected checksum: delete it and run again"
    }
    # A fresh name no other file has: created here, so only this run's file is ever removed.
    $tmp = "$Target.$([guid]::NewGuid().ToString('N')).part"
    $made = $false
    try {
        [IO.File]::Open($tmp, [IO.FileMode]::CreateNew).Dispose()
        $made = $true
        Invoke-WebRequest -Uri $Url -OutFile $tmp -UseBasicParsing
        if ((Get-FileHash -LiteralPath $tmp -Algorithm SHA256).Hash -ne $Sha256) {
            throw "$name downloaded but does not match its expected checksum"
        }
        Move-Item -LiteralPath $tmp -Destination $Target
        $made = $false
        Write-Host "fetched $name ($((Get-Item -LiteralPath $Target).Length) bytes)"
    } finally {
        if ($made -and (Test-Path -LiteralPath $tmp)) { Remove-Item -LiteralPath $tmp -Force }
    }
}

$cmu = "https://raw.githubusercontent.com/cmusphinx/cmudict/74790861f652b15e4ac49015a90074ad62a27690"
$files = @(
    @{ Url = "$cmu/cmudict.dict"; Out = "cmudict.dict"; Sha = "81917843C7F44CE2B094AC63873C2C7A4CF802040792C455BA3CA406891C3D22" },
    @{ Url = "$cmu/LICENSE"; Out = "LICENSE-cmudict"; Sha = "BD4CE8E44170A5F9F481310CA85C51DE3C4F851A65E679B40E603B143BD3542A" },
    # The original CRR (Ghent) URL now returns 404; this is a plain-text mirror of the same file.
    # The official source is the paper's supplementary .xlsx (Springer, doi:10.3758/s13428-013-0403-5).
    @{ Url = "https://raw.githubusercontent.com/ArtsEngine/concreteness/0e52728a0c419c7755924b6c8b9d467b3c01720b/Concreteness_ratings_Brysbaert_et_al_BRM.txt"; Out = "concreteness.txt"; Sha = "0B4082DBD38585B0EE1FD258145B7A50592F8D0D98E5FC6B6844CEEF3CD8ECC8"; Optional = $true }
)

foreach ($f in $files) {
    try {
        Get-Asset $f.Url (Join-Path $Dest $f.Out) $f.Sha
    } catch {
        if ($f.Optional) { Write-Warning "optional asset $($f.Out) not fetched: $($_.Exception.Message)" }
        else { throw }
    }
}

if ($Fiction) { $Treebank = $true }
if ($Treebank) {
    $banks = @(@{ Repo = "UD_English-EWT"; Dir = "ud-ewt"; Prefix = "en_ewt"; Commit = "491be069d36e378f67c29f183699eea88308ea42"; Sha = @{
        train = "FA6B2C9FC048273EE52F9609BCDC5880DF366B6B72847E01A353259EA78C2A37"
        dev = "EBD876F58675824910A380E1C28145739856A0D595FC44851D577D0E7047F356"
        test = "5B5DF91CA23677345B941DC58D81617753E0D2D8BEE12094E2A25CEAD3C18973"
        LICENSE = "B3D1B0F4C6AE151F7EB78738F46EBD5EE140F8A7F76501BA26AF123140D35AE7" } })
    if ($Fiction) {
        $banks += @{ Repo = "UD_English-GUM"; Dir = "ud-gum"; Prefix = "en_gum"; Commit = "8e168382a25686ca6253deb7c4ef839494ddb154"; Sha = @{
            train = "4672BC446B6F516877B023384D2E33952BB012ACA052506B197C92DDBA67B78E"
            dev = "ED955AA38FE62D3C2670701EF92DD577608A9A10C5EE452E6990DC3D1FE3C7CE"
            test = "40854B004A1475412C8CDD0BA9536D77E4876467238D8E035718DD33BD29C1E3"
            LICENSE = "B6310E2DF084D7CF04D592A748A1449439768AFE8C68D49A4248237DB646915F" } }
        $banks += @{ Repo = "UD_English-LinES"; Dir = "ud-lines"; Prefix = "en_lines"; Commit = "a4d79cb15c8a9a592ebf90cfa3359a77c9c78909"; Sha = @{
            train = "0AD4C08932193AC5A9C85EED42B6AAD55F8C9B52FE73D3D97D823D7D267FFECA"
            dev = "13FB16575020DD7FE0225EBE1C20AF52CDFF9376F0EA25A1EC4060F808A692DD"
            test = "A33E96C663BB1E03D119C29E02462A6BA465B82C125DAF7163038D7504524CC2"
            LICENSE = "A1A144343155ABB2EEABDF4F90B26054BE0BC341C648D2DC463958288F771DD8" } }
    }
    foreach ($bank in $banks) {
        $ud = Join-Path $Dest $bank.Dir
        New-Item -ItemType Directory -Force $ud | Out-Null
        $base = "https://raw.githubusercontent.com/UniversalDependencies/$($bank.Repo)/$($bank.Commit)"
        foreach ($split in @("train", "dev", "test")) {
            $name = "$($bank.Prefix)-ud-$split.conllu"
            Get-Asset "$base/$name" (Join-Path $ud $name) $bank.Sha[$split]
        }
        Get-Asset "$base/LICENSE.txt" (Join-Path $ud "LICENSE.txt") $bank.Sha["LICENSE"]
    }
    Push-Location $repo
    try {
        cargo run --release -p deck-train -- $Dest
        if ($LASTEXITCODE -ne 0) { throw "deck-train failed" }
        if ($Fiction) {
            cargo run --release -p deck-train -- $Dest --with gum,lines --out pos-fiction.bin
            if ($LASTEXITCODE -ne 0) { throw "deck-train failed" }
        }
    } finally { Pop-Location }
}
