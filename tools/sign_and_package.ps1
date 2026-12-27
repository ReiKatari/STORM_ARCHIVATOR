$ErrorActionPreference = "Stop"
$Root = Split-Path -Parent $PSScriptRoot
Set-Location $Root

$Version = "1.3.6"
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
$MakeAppx = Get-ChildItem "C:\Program Files (x86)\Windows Kits\10\bin\*\x64\makeappx.exe" | Sort-Object FullName | Select-Object -Last 1 -ExpandProperty FullName
if (-not $MakeAppx) { throw "makeappx.exe not found" }

# 1. Stage and sign main binary + native SFX stub + Windows 11 shell extension DLL
$ReleaseExe = Join-Path $Root "target\release\storm_archivator.exe"
$ReleaseSfx = Join-Path $Root "target\release\storm_sfx.exe"
$ReleaseShellDll = Join-Path $Root "shell_ext\target\release\storm_shell_ext.dll"
if (-not (Test-Path $ReleaseExe)) { throw "Release exe missing: $ReleaseExe" }
if (-not (Test-Path $ReleaseSfx)) { throw "Release SFX stub missing: $ReleaseSfx" }
if (-not (Test-Path $ReleaseShellDll)) { throw "Release shell extension DLL missing: $ReleaseShellDll" }

# Verify embedded PE FileVersion matches $Version (prevents shipping stale binaries!)
foreach ($pe in @($ReleaseExe, $ReleaseShellDll)) {
    $fv = (Get-Item $pe).VersionInfo.FileVersion
    if ($fv -and -not $fv.StartsWith($Version)) {
        throw "Stale binary detected: $(Split-Path -Leaf $pe) has FileVersion='$fv', expected '$Version.*'. Rebuild release first!"
    }
}

$StageDir = Join-Path $Root "WORK\stage"
$FilesDir = Join-Path $Root "Files"
New-Item -ItemType Directory -Force -Path $StageDir, $FilesDir | Out-Null
Remove-Item "$StageDir\*" -Recurse -Force -ErrorAction SilentlyContinue

$StagedExe = Join-Path $StageDir "STORM ARCHIVATOR.exe"
$StagedSfx = Join-Path $StageDir "storm_sfx.exe"
$StagedShellDll = Join-Path $StageDir "storm_shell_ext.dll"
$StagedMsix = Join-Path $StageDir "storm_shell_ext.msix"
Copy-Item $ReleaseExe $StagedExe -Force
Copy-Item $ReleaseSfx $StagedSfx -Force
Copy-Item $ReleaseShellDll $StagedShellDll -Force

function Invoke-StormSign {
    param(
        [Parameter(Mandatory = $true)][string]$FilePath,
        [Parameter(Mandatory = $true)][string]$Description
    )
    Write-Host "[SIGN] Signing $(Split-Path -Leaf $FilePath)..."
    $tsOk = $false
    foreach ($tsUrl in @("http://timestamp.digicert.com", "http://timestamp.sectigo.com")) {
        & $SignTool sign /f $PfxFile /p $CertPass /fd SHA256 /tr $tsUrl /td SHA256 /d $Description $FilePath
        if ($LASTEXITCODE -eq 0) {
            $tsOk = $true
            break
        }
        Write-Warning "[SIGN] Timestamp server $tsUrl unavailable, trying fallback..."
    }
    if (-not $tsOk) {
        Write-Warning "[SIGN] Signing $(Split-Path -Leaf $FilePath) without RFC 3161 timestamp (offline fallback)."
        & $SignTool sign /f $PfxFile /p $CertPass /fd SHA256 /d $Description $FilePath
        if ($LASTEXITCODE -ne 0) { throw "signtool failed for $FilePath" }
    }
}

Invoke-StormSign -FilePath $StagedExe -Description "STORM ARCHIVATOR"
Invoke-StormSign -FilePath $StagedSfx -Description "STORM ARCHIVATOR SFX"
Invoke-StormSign -FilePath $StagedShellDll -Description "STORM ARCHIVATOR Shell Extension"

# 1b. Pack and sign Windows 11 Sparse MSIX package for top-level Explorer menu
$MsixStage = Join-Path $Root "WORK\msix_stage"
Remove-Item $MsixStage -Recurse -Force -ErrorAction SilentlyContinue
New-Item -ItemType Directory -Force -Path $MsixStage | Out-Null
Copy-Item (Join-Path $Root "shell_ext\AppxManifest.xml") (Join-Path $MsixStage "AppxManifest.xml") -Force

Add-Type -AssemblyName System.Drawing
$SrcIcon = [System.Drawing.Image]::FromFile((Join-Path $Root "assets\icon.png"))
try {
    foreach ($spec in @(
        @{ Name = "StoreLogo.png"; Size = 50 },
        @{ Name = "Square150x150Logo.png"; Size = 150 },
        @{ Name = "Square44x44Logo.png"; Size = 44 },
        @{ Name = "Square44x44Logo.altform-unplated_targetsize-16.png"; Size = 16 },
        @{ Name = "Square44x44Logo.altform-unplated_targetsize-24.png"; Size = 24 },
        @{ Name = "Square44x44Logo.altform-unplated_targetsize-32.png"; Size = 32 },
        @{ Name = "Square44x44Logo.altform-unplated_targetsize-48.png"; Size = 48 },
        @{ Name = "Square44x44Logo.altform-unplated_targetsize-256.png"; Size = 256 }
    )) {
        $bmp = New-Object System.Drawing.Bitmap($spec.Size, $spec.Size)
        $g = [System.Drawing.Graphics]::FromImage($bmp)
        $g.InterpolationMode = [System.Drawing.Drawing2D.InterpolationMode]::HighQualityBicubic
        $g.SmoothingMode = [System.Drawing.Drawing2D.SmoothingMode]::HighQuality
        $g.PixelOffsetMode = [System.Drawing.Drawing2D.PixelOffsetMode]::HighQuality
        $g.Clear([System.Drawing.Color]::Transparent)
        $g.DrawImage($SrcIcon, 0, 0, $spec.Size, $spec.Size)
        $g.Dispose()
        $bmp.Save((Join-Path $MsixStage $spec.Name), [System.Drawing.Imaging.ImageFormat]::Png)
        $bmp.Dispose()
    }
} finally {
    $SrcIcon.Dispose()
}

Write-Host "[MSIX] Packing storm_shell_ext.msix..."
& $MakeAppx pack /d $MsixStage /p $StagedMsix /nv /o
if ($LASTEXITCODE -ne 0) { throw "makeappx failed for storm_shell_ext.msix" }

Invoke-StormSign -FilePath $StagedMsix -Description "STORM ARCHIVATOR Shell Extension"

# 2. Build Portable ZIP (with .portable marker and data/)
$PortableStage = Join-Path $Root "WORK\portable_stage"
Remove-Item $PortableStage -Recurse -Force -ErrorAction SilentlyContinue
New-Item -ItemType Directory -Force -Path (Join-Path $PortableStage "data") | Out-Null
Copy-Item $StagedExe (Join-Path $PortableStage "STORM ARCHIVATOR.exe") -Force
Copy-Item $StagedSfx (Join-Path $PortableStage "storm_sfx.exe") -Force
Copy-Item $StagedShellDll (Join-Path $PortableStage "storm_shell_ext.dll") -Force
Copy-Item $StagedMsix (Join-Path $PortableStage "storm_shell_ext.msix") -Force
Copy-Item (Join-Path $Root "LICENSE") (Join-Path $PortableStage "LICENSE") -Force
Copy-Item (Join-Path $Root "THIRD_PARTY_NOTICES.txt") (Join-Path $PortableStage "THIRD_PARTY_NOTICES.txt") -Force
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
Copy-Item $StagedShellDll (Join-Path $InstallStage "storm_shell_ext.dll") -Force
Copy-Item $StagedMsix (Join-Path $InstallStage "storm_shell_ext.msix") -Force
Copy-Item (Join-Path $Root "LICENSE") (Join-Path $InstallStage "LICENSE") -Force
Copy-Item (Join-Path $Root "THIRD_PARTY_NOTICES.txt") (Join-Path $InstallStage "THIRD_PARTY_NOTICES.txt") -Force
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
Invoke-StormSign -FilePath $SetupDst -Description "STORM ARCHIVATOR"

# Verify signatures (fail-closed!) & report sizes + SHA-256 + write manifest
$ShaLines = @()
foreach ($f in @($SetupDst, $PortableZip)) {
    $sz = [math]::Round((Get-Item $f).Length / 1MB, 2)
    $bytes = (Get-Item $f).Length
    $hash = (Get-FileHash $f -Algorithm SHA256).Hash.ToLower()
    $leaf = Split-Path -Leaf $f
    Write-Host "[ASSET] $leaf | ${sz} MB ($bytes bytes) | SHA256: $hash"
    $ShaLines += "$hash *$leaf"
}
$ShaManifest = Join-Path $FilesDir "STORM_ARCHIVATOR_${Version}.sha256"
Set-Content -Path $ShaManifest -Value $ShaLines -Encoding ASCII
Write-Host "[MANIFEST] Wrote $ShaManifest"
foreach ($bin in @($StagedExe, $StagedSfx, $StagedShellDll, $StagedMsix, $SetupDst)) {
    $sig = Get-AuthenticodeSignature $bin
    $ts = if ($sig.TimeStamperCertificate) { "Timestamped" } else { "NoTimestamp" }
    Write-Host "[SIGNATURE] $(Split-Path -Leaf $bin) | Status=$($sig.Status) | $ts | Subject=$($sig.SignerCertificate.Subject)"
    if ($sig.Status -ne "Valid") {
        throw "Fail-closed signature check failed for $(Split-Path -Leaf $bin): Status=$($sig.Status) ($($sig.StatusMessage))"
    }
}
