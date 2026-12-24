param(
    [Parameter(Mandatory = $false)]
    [string[]]$Files = @(
        (Join-Path $PSScriptRoot "..\target\release\lumen.exe"),
        (Join-Path $PSScriptRoot "..\..\LumenSetup.exe")
    )
)

$ErrorActionPreference = "Stop"

# Locate Windows SDK signtool.exe
$signtool = (Get-Command signtool.exe -ErrorAction SilentlyContinue | Select-Object -First 1 -ExpandProperty Source)
if (-not $signtool) {
    $candidates = Get-ChildItem "C:\Program Files (x86)\Windows Kits\10\bin\*\x64\signtool.exe" -ErrorAction SilentlyContinue |
        Sort-Object FullName -Descending
    $signtool = $candidates | Select-Object -First 1 -ExpandProperty FullName
}
if (-not $signtool) {
    throw "signtool.exe not found. Install the Windows 10/11 SDK."
}

$pfx = $env:LUMEN_SIGN_PFX
$password = $env:LUMEN_SIGN_PASSWORD
$thumbprint = $env:LUMEN_SIGN_THUMBPRINT
$timestampUrl = if ($env:LUMEN_TIMESTAMP_URL) { $env:LUMEN_TIMESTAMP_URL } else { "http://timestamp.digicert.com" }

if (-not $pfx -and -not $thumbprint) {
    throw "Set LUMEN_SIGN_PFX (and LUMEN_SIGN_PASSWORD) or LUMEN_SIGN_THUMBPRINT to sign with a trusted Windows Code Signing certificate."
}

foreach ($file in $Files) {
    if (-not (Test-Path $file)) {
        Write-Warning "Skipping missing file: $file"
        continue
    }
    $resolved = (Resolve-Path $file).Path
    Write-Host "Signing $resolved ..."
    $args = @("sign", "/fd", "SHA256", "/tr", $timestampUrl, "/td", "SHA256", "/d", "Lumen Browser")
    if ($pfx) {
        $args += @("/f", $pfx)
        if ($password) {
            $args += @("/p", $password)
        }
    } else {
        $args += @("/sha1", $thumbprint)
    }
    $args += $resolved
    & $signtool @args
    if ($LASTEXITCODE -ne 0) {
        throw "signtool failed for $resolved (exit code $LASTEXITCODE)"
    }
    & $signtool verify /pa /v $resolved | Out-Null
    if ($LASTEXITCODE -ne 0) {
        Write-Warning "Signature verification returned exit code $LASTEXITCODE for $resolved (is the certificate publicly trusted?)"
    } else {
        Write-Host "Verified trusted signature: $resolved"
    }
}
