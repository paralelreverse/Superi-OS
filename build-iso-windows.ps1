<#
.SYNOPSIS
    Builds the Ultima OS live and installer ISO (AMD, Intel and NVIDIA) on your own
    Windows PC using WSL2 + Podman. Needs about 60 GB; the GitHub workflow
    "Build Ultima OS ISO" does the same without using this PC.

.EXAMPLE
    .\build-iso-windows.bat
    .\build-iso-windows.ps1 -FedoraVersion 45
#>
[CmdletBinding()]
param(
    [string]$Distro = 'Ubuntu',

    [string]$FedoraVersion = '45'
)

$ErrorActionPreference = 'Stop'

function Write-Step([string]$Msg) {
    Write-Host "`n[Ultima OS ISO Builder] $Msg" -ForegroundColor Yellow
}

function Test-IsAdmin {
    $identity = [Security.Principal.WindowsIdentity]::GetCurrent()
    $principal = New-Object Security.Principal.WindowsPrincipal($identity)
    return $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
}

$RepoRoot = Split-Path -Parent $MyInvocation.MyCommand.Path
$DriveLetter = (Split-Path -Qualifier $RepoRoot).TrimEnd(':')
$FreeGB = [math]::Round(((Get-PSDrive -Name $DriveLetter).Free / 1GB), 1)
Write-Step "Workspace: $RepoRoot | Fedora: $FedoraVersion | Free space on ${DriveLetter}: ${FreeGB} GB"

if ($FreeGB -lt 25) {
    Write-Warning "Less than 25 GB free on ${DriveLetter}: (${FreeGB} GB). Building a Fedora COSMIC Atomic ISO typically needs 20-25 GB."
}

# 1. Check whether WSL2 is installed
$wslInstalled = $false
try {
    $null = & wsl.exe --status 2>&1
    if ($LASTEXITCODE -eq 0) { $wslInstalled = $true }
} catch {
    $wslInstalled = $false
}

if (-not $wslInstalled) {
    Write-Step "WSL2 is not installed on this Windows PC yet."
    if (-not (Test-IsAdmin)) {
        Write-Host "Requesting Administrator privileges to install WSL2 ($Distro)..." -ForegroundColor Cyan
        Start-Process powershell.exe -Verb RunAs -ArgumentList @(
            '-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', "`"$PSCommandPath`"",
            '-Distro', $Distro, '-FedoraVersion', $FedoraVersion
        )
        exit 0
    }
    Write-Step "Installing WSL2 + $Distro..."
    & wsl.exe --install -d $Distro
    Write-Host ""
    Write-Host "========================================================================" -ForegroundColor Green
    Write-Host " WSL2 installation initiated." -ForegroundColor Green
    Write-Host " 1. Reboot Windows once to finish enabling the WSL2 Linux kernel." -ForegroundColor Green
    Write-Host " 2. If $Distro opens after reboot, create a Linux username/password." -ForegroundColor Green
    Write-Host " 3. Re-run .\build-iso-windows.bat to compile, test, and build the ISO." -ForegroundColor Green
    Write-Host "========================================================================" -ForegroundColor Green
    exit 0
}

# 2. Pick an installed WSL2 distro (preferring $Distro)
$rawDistros = & wsl.exe --list --quiet 2>$null
$distros = @()
foreach ($line in $rawDistros) {
    $clean = ($line -replace "`0", '').Trim()
    if ($clean -and $clean -notmatch 'docker-desktop') {
        $distros += $clean
    }
}

$TargetDistro = $null
if ($distros -contains $Distro) {
    $TargetDistro = $Distro
} elseif ($distros.Count -gt 0) {
    $TargetDistro = $distros[0]
} else {
    Write-Step "No Linux WSL2 distro installed yet. Installing $Distro..."
    & wsl.exe --install -d $Distro
    Write-Host "Finish setting up $Distro, then re-run .\build-iso-windows.bat." -ForegroundColor Green
    exit 0
}

Write-Step "Using WSL2 distro: $TargetDistro"

# Enable sparse VHDX mode so deleted build artifacts return free space to C: automatically
try {
    & wsl.exe --manage $TargetDistro --set-sparse true --allow-unsafe 2>$null | Out-Null
} catch {}

# Convert Windows repo path to WSL /mnt/<drive>/... path
$WslRepoPath = "/mnt/$($DriveLetter.ToLower())" + ($RepoRoot.Substring(2) -replace '\\', '/')
$WinOutputDir = Join-Path $RepoRoot "output\ultima-atomic-main"
$WslOutputDir = "/mnt/$($DriveLetter.ToLower())" + ($WinOutputDir.Substring(2) -replace '\\', '/')
New-Item -ItemType Directory -Force -Path $WinOutputDir | Out-Null

# 3. Provision Podman & loop devices inside WSL2
Write-Step "Provisioning Podman, rsync, and loop devices inside WSL2 ($TargetDistro)..."
$prepCmd = @'
set -euo pipefail
if ! command -v podman >/dev/null 2>&1 || ! command -v rsync >/dev/null 2>&1 || ! command -v xorriso >/dev/null 2>&1 || ! command -v implantisomd5 >/dev/null 2>&1; then
  if command -v apt-get >/dev/null 2>&1; then
    export DEBIAN_FRONTEND=noninteractive
    apt-get update -qq
    apt-get install -y -qq podman rsync uidmap slirp4netns fuse-overlayfs util-linux ca-certificates skopeo squashfs-tools xorriso mtools dosfstools isomd5sum grub-common grub-pc-bin
  elif command -v dnf >/dev/null 2>&1; then
    dnf install -y -q podman rsync util-linux ca-certificates skopeo squashfs-tools xorriso mtools dosfstools isomd5sum grub2-tools grub2-pc-modules
  fi
fi
modprobe loop 2>/dev/null || true
'@ -replace "`r`n", "`n"

& wsl.exe -d $TargetDistro -u root -- bash -lc $prepCmd
if ($LASTEXITCODE -ne 0) { throw "Failed to provision Podman inside WSL2." }

# 4. Sync workspace into native WSL2 ext4 (/root/ultima-os-build) for fast, bug-free builds
Write-Step "Syncing workspace into native WSL2 ext4 (/root/ultima-os-build)..."
$syncCmd = @"
set -euo pipefail
mkdir -p /root/ultima-os-build
rsync -a --delete --exclude 'target/' --exclude 'output/' --exclude '.git/' '${WslRepoPath}/' /root/ultima-os-build/
sed -i 's/\r$//' /root/ultima-os-build/scripts/*.sh
chmod +x /root/ultima-os-build/scripts/*.sh
"@ -replace "`r`n", "`n"

& wsl.exe -d $TargetDistro -u root -- bash -lc $syncCmd
if ($LASTEXITCODE -ne 0) { throw "Failed to sync workspace into WSL2." }

# 5. Execute the 3-gate proof + ISO build inside WSL2
Write-Step "Running 3-Gate Proof (cargo test + cargo build + bootc container lint + live ISO)..."
$buildCmd = @"
set -euo pipefail
cd /root/ultima-os-build
FEDORA_VERSION='${FedoraVersion}' bash scripts/build-iso.sh
cp -f /root/ultima-os-build/output/ultima-atomic-main/ultima-os-45-x86_64.iso* '${WslOutputDir}/'
fstrim / 2>/dev/null || true
"@ -replace "`r`n", "`n"

& wsl.exe -d $TargetDistro -u root -- bash -lc $buildCmd
if ($LASTEXITCODE -ne 0) { throw "ISO build failed inside WSL2. Review the output above." }

$IsoPath = Join-Path $WinOutputDir "ultima-os-45-x86_64.iso"
$ShaPath = "$IsoPath.sha256"

Write-Host ""
Write-Host "========================================================================" -ForegroundColor Green
Write-Host " SUCCESS: Bootable Ultima OS PC Installer ISO is ready!" -ForegroundColor Green
Write-Host " ISO   : $IsoPath" -ForegroundColor Green
Write-Host " SHA256: $ShaPath" -ForegroundColor Green
Write-Host "" -ForegroundColor Green
Write-Host " To flash onto a USB stick for a PC:" -ForegroundColor Cyan
Write-Host "   - Fedora Media Writer (recommended), Ventoy, or Rufus (DD Image mode)" -ForegroundColor Cyan
Write-Host "========================================================================" -ForegroundColor Green
