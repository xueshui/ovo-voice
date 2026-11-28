#requires -Version 5.0
<#
    Publish the OVO Windows client as a commercial self-contained single-file build.

    Usage:
        powershell -ExecutionPolicy Bypass -File .\publish.ps1
        powershell -ExecutionPolicy Bypass -File .\publish.ps1 -Version 1.0.1

    Output:
        src\VoxMesh.Client\dist\Ovo.Client.exe
        src\VoxMesh.Client\dist\SHA256SUMS.txt
#>
param(
    [string]$Version = "1.0.0",
    [string]$Runtime = "win-x64"
)

$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $MyInvocation.MyCommand.Path
$project = Join-Path $root "src\VoxMesh.Client"
$dist = Join-Path $project "dist"

if (-not (Test-Path $project)) {
    throw "Project not found: $project"
}

# Stop a running copy so the output executable is not locked.
Get-Process -Name "Ovo.Client" -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
Start-Sleep -Milliseconds 300

if (Test-Path $dist) {
    Get-ChildItem $dist -Force | Remove-Item -Recurse -Force
} else {
    New-Item -ItemType Directory -Path $dist | Out-Null
}

$version4 = "$Version.0"
$publishArgs = @(
    "publish", $project,
    "-c", "Release",
    "-r", $Runtime,
    "--self-contained", "true",
    "-p:PublishSingleFile=true",
    "-p:IncludeNativeLibrariesForSelfExtract=true",
    "-p:EnableCompressionInSingleFile=true",
    "-p:PublishReadyToRun=true",
    "-p:DebugType=none",
    "-p:DebugSymbols=false",
    "-p:Version=$Version",
    "-p:AssemblyVersion=$version4",
    "-p:FileVersion=$version4",
    "-p:InformationalVersion=$Version",
    "-o", $dist
)

Write-Host "Publishing OVO $Version ($Runtime)..."
& dotnet @publishArgs
if ($LASTEXITCODE -ne 0) {
    throw "dotnet publish failed with exit code $LASTEXITCODE"
}

# Commercial build: keep only the executable, no symbols or XML docs.
Get-ChildItem $dist -Recurse -File -ErrorAction SilentlyContinue |
    Where-Object { $_.Extension -eq ".pdb" -or $_.Extension -eq ".xml" } |
    Remove-Item -Force -ErrorAction SilentlyContinue

$exe = Join-Path $dist "Ovo.Client.exe"
if (-not (Test-Path $exe)) {
    throw "Missing output: $exe"
}

$item = Get-Item $exe
$hash = (Get-FileHash $exe -Algorithm SHA256).Hash.ToLower()
"$hash  Ovo.Client.exe" | Set-Content -Path (Join-Path $dist "SHA256SUMS.txt") -Encoding ASCII

$info = $item.VersionInfo
Write-Host ""
Write-Host "Output : $exe"
Write-Host ("Size   : {0:N1} MB ({1:N0} bytes)" -f ($item.Length / 1MB), $item.Length)
Write-Host ("Product: {0} {1}" -f $info.ProductName, $info.ProductVersion)
Write-Host ("File   : {0} {1}" -f $info.FileDescription, $info.FileVersion)
Write-Host ("Company: {0}" -f $info.CompanyName)
Write-Host ("SHA256 : {0}" -f $hash)
Write-Host "Publish OK."
