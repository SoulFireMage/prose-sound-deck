# Downloads the data assets the Prose Sound Deck needs into ./assets (git-ignored).
# CMUdict: BSD-style licence (see assets/LICENSE-cmudict after download).
# Brysbaert et al. (2014) concreteness ratings: research data set, downloaded for local use only.
# It is NOT redistributed by this repository. Check its terms before bundling it anywhere.
param([string]$Dest = (Join-Path $PSScriptRoot "..\assets"))

$ErrorActionPreference = "Stop"
New-Item -ItemType Directory -Force $Dest | Out-Null

$files = @(
    @{ Url = "https://raw.githubusercontent.com/cmusphinx/cmudict/master/cmudict.dict"; Out = "cmudict.dict" },
    @{ Url = "https://raw.githubusercontent.com/cmusphinx/cmudict/master/LICENSE"; Out = "LICENSE-cmudict" },
    # The original CRR (Ghent) URL now returns 404; this is a plain-text mirror of the same file.
    # The official source is the paper's supplementary .xlsx (Springer, doi:10.3758/s13428-013-0403-5).
    @{ Url = "https://raw.githubusercontent.com/ArtsEngine/concreteness/master/Concreteness_ratings_Brysbaert_et_al_BRM.txt"; Out = "concreteness.txt"; Optional = $true }
)

foreach ($f in $files) {
    $target = Join-Path $Dest $f.Out
    if (Test-Path $target) { Write-Host "exists  $($f.Out)"; continue }
    try {
        Invoke-WebRequest -Uri $f.Url -OutFile $target -UseBasicParsing
        Write-Host "fetched $($f.Out) ($((Get-Item $target).Length) bytes)"
    } catch {
        if ($f.Optional) { Write-Warning "optional asset $($f.Out) not fetched: $($_.Exception.Message)" }
        else { throw }
    }
}
