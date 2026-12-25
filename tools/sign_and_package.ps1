$ErrorActionPreference = "Stop"
$Root = Split-Path -Parent $PSScriptRoot
Set-Location $Root

$Version = "1.2.1"
$PropsPath = "F:\STORM ALL PROJECTS\.storm-secrets\storm_signing.properties"
if (-not (Test-Path $PropsPath)) {
    throw "Signing properties not found at $PropsPath"
}
$Props = @{}
Get-Content $PropsPath | ForEach-Object {
    $line = $_.Trim()
    if ($line -and -not $line.StartsWith("#") -and $line.Contains("=")) {
        $idx = $line.IndexOf("=")
        $Props[$line.Substring(0, $idx).Trim()] = $line.Substring($idx + 1).Trim()
    }
}
$PfxFile = $Props["STORM_PFX_FILE"]
$CertPass = $Props["STORM_CERT_PASSWORD"]
$SignTool = Get-ChildItem "C:\Program Files (x86)\Windows Kits\10\bin\*\x64\signtool.exe" | Sort-Object FullName | Select-Object -Last 1 -ExpandProperty FullName
if (-not $SignTool) { throw "signtool.exe not found" }

# 1. Stage and sign main binary + native SFX stub
$ReleaseExe = Join-Path $Root "target\release\storm_archivator.exe"
$ReleaseSfx = Join-Path $Root "target\release\storm_sfx.exe"
if (-not (Test-Path $ReleaseExe)) { throw "Release exe missing: $ReleaseExe" }
if (-not (Test-Path $ReleaseSfx)) { throw "Release SFX stub missing: $ReleaseSfx" }

$StageDir = Join-Path $Root "WORK\stage"
$FilesDir = Join-Path $Root "Files"
New-Item -ItemType Directory -Force -Path $StageDir, $FilesDir | Out-Null
Remove-Item "$StageDir\*" -Recurse -Force -ErrorAction SilentlyContinue

$StagedExe = Join-Path $StageDir "STORM ARCHIVATOR.exe"
$StagedSfx = Join-Path $StageDir "storm_sfx.exe"
Copy-Item $ReleaseExe $StagedExe -Force
Copy-Item $ReleaseSfx $StagedSfx -Force

Write-Host "[SIGN] Signing STORM ARCHIVATOR.exe..."
& $SignTool sign /f $PfxFile /p $CertPass /fd SHA256 /d "STORM ARCHIVATOR" $StagedExe
if ($LASTEXITCODE -ne 0) { throw "signtool failed for main exe" }

Write-Host "[SIGN] Signing storm_sfx.exe..."
& $SignTool sign /f $PfxFile /p $CertPass /fd SHA256 /d "STORM ARCHIVATOR SFX" $StagedSfx
if ($LASTEXITCODE -ne 0) { throw "signtool failed for sfx stub" }

# 2. Build Portable ZIP (with .portable marker and data/)
$PortableStage = Join-Path $Root "WORK\portable_stage"
Remove-Item $PortableStage -Recurse -Force -ErrorAction SilentlyContinue
New-Item -ItemType Directory -Force -Path (Join-Path $PortableStage "data") | Out-Null
Copy-Item $StagedExe (Join-Path $PortableStage "STORM ARCHIVATOR.exe") -Force
Copy-Item $StagedSfx (Join-Path $PortableStage "storm_sfx.exe") -Force
Set-Content -Path (Join-Path $PortableStage ".portable") -Value "portable=true" -Encoding UTF8
New-Item -ItemType Directory -Force -Path (Join-Path $PortableStage "assets\guide") | Out-Null
Copy-Item (Join-Path $Root "assets\AppIcon.ico") (Join-Path $PortableStage "assets\AppIcon.ico") -Force
if (Test-Path (Join-Path $Root "assets\guide")) {
    Copy-Item (Join-Path $Root "assets\guide\*") (Join-Path $PortableStage "assets\guide\") -Force -ErrorAction SilentlyContinue
}

$PortableZip = Join-Path $FilesDir "STORM_ARCHIVATOR_${Version}_Portable.zip"
Remove-Item $PortableZip -Force -ErrorAction SilentlyContinue
Compress-Archive -Path "$PortableStage\*" -DestinationPath $PortableZip -CompressionLevel Optimal
Write-Host "[PORTABLE] Built $PortableZip"

# 3. Build embedded Payload.zip for installer (no .portable marker)
$InstallStage = Join-Path $Root "WORK\install_stage"
Remove-Item $InstallStage -Recurse -Force -ErrorAction SilentlyContinue
New-Item -ItemType Directory -Force -Path (Join-Path $InstallStage "assets\guide") | Out-Null
Copy-Item $StagedExe (Join-Path $InstallStage "STORM ARCHIVATOR.exe") -Force
Copy-Item $StagedSfx (Join-Path $InstallStage "storm_sfx.exe") -Force
Copy-Item (Join-Path $Root "assets\AppIcon.ico") (Join-Path $InstallStage "assets\AppIcon.ico") -Force
if (Test-Path (Join-Path $Root "assets\guide")) {
    Copy-Item (Join-Path $Root "assets\guide\*") (Join-Path $InstallStage "assets\guide\") -Force -ErrorAction SilentlyContinue
}

$PayloadZip = Join-Path $Root "installer\Payload.zip"
Remove-Item $PayloadZip -Force -ErrorAction SilentlyContinue
Compress-Archive -Path "$InstallStage\*" -DestinationPath $PayloadZip -CompressionLevel Optimal
Write-Host "[PAYLOAD] Built $PayloadZip"

# 4. Publish single-file installer
$PubDir = Join-Path $Root "WORK\installer_pub"
Remove-Item $PubDir -Recurse -Force -ErrorAction SilentlyContinue
dotnet publish (Join-Path $Root "installer\StormArchivator.Installer.csproj") -c Release -r win-x64 --self-contained true -p:PublishSingleFile=true -p:IncludeNativeLibrariesForSelfExtract=true -p:EnableCompressionInSingleFile=true -o $PubDir
if ($LASTEXITCODE -ne 0) { throw "dotnet publish installer failed" }

$SetupSrc = Join-Path $PubDir "STORM_ARCHIVATOR_${Version}_Setup.exe"
$SetupDst = Join-Path $FilesDir "STORM_ARCHIVATOR_${Version}_Setup.exe"
Copy-Item $SetupSrc $SetupDst -Force

# 5. Sign Setup.exe
Write-Host "[SIGN] Signing $SetupDst..."
& $SignTool sign /f $PfxFile /p $CertPass /fd SHA256 /d "STORM ARCHIVATOR" $SetupDst
if ($LASTEXITCODE -ne 0) { throw "signtool failed for Setup.exe" }

# Verify signatures & report sizes + SHA-256
foreach ($f in @($SetupDst, $PortableZip)) {
    $sz = [math]::Round((Get-Item $f).Length / 1MB, 2)
    $bytes = (Get-Item $f).Length
    $hash = (Get-FileHash $f -Algorithm SHA256).Hash.ToLower()
    Write-Host "[ASSET] $(Split-Path -Leaf $f) | ${sz} MB ($bytes bytes) | SHA256: $hash"
}
foreach ($bin in @($StagedExe, $StagedSfx, $SetupDst)) {
    $sig = Get-AuthenticodeSignature $bin
    Write-Host "[SIGNATURE] $(Split-Path -Leaf $bin) | Status=$($sig.Status) | Subject=$($sig.SignerCertificate.Subject)"
}
