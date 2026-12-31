#requires -Version 5.1
<#
.SYNOPSIS
    Builds sodium in release mode and installs its binaries.

.DESCRIPTION
    Installs system-wide (C:\Program Files\Sodium) when possible, otherwise
    falls back to a per-user install (%LOCALAPPDATA%\Sodium) automatically -
    no need to explicitly "run as Administrator" unless Program Files
    genuinely isn't writable for you:

      - Running elevated (Administrator)      -> always system-wide.
      - Not elevated, but Program Files IS
        writable for your account already      -> system-wide anyway, no
                                                   elevation needed.
      - Not elevated and Program Files isn't
        writable                                -> falls back to a local,
                                                   per-user install.

    Pass -UiAccess (requires an elevated Administrator PowerShell) to build
    sodium-terminal with Windows uiAccess="true", sign it with a locally
    trusted code-signing certificate, and install it under C:\Program Files\Sodium
    so Windows places its always-on-top window in the ZBID_UIACCESS band
    (above Task Manager and shell surfaces).

    Pass -TerminalOnly to only rebuild/install sodium-terminal.exe, and
    -Launch to start sodium-terminal after installing.

    Either way, "sodium terminal" (as "Sodium") becomes searchable from the Start Menu.
#>
param(
    [switch]$UiAccess,
    [switch]$TerminalOnly,
    [switch]$Launch
)

$ErrorActionPreference = "Stop"

function Test-Admin {
    $id = [Security.Principal.WindowsIdentity]::GetCurrent()
    $principal = New-Object Security.Principal.WindowsPrincipal($id)
    return $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
}

function Test-DirWritable {
    param([string]$Path)
    try {
        New-Item -ItemType Directory -Force -Path $Path -ErrorAction Stop | Out-Null
        $probe = Join-Path $Path (".sodium-write-test-$([guid]::NewGuid())")
        [IO.File]::WriteAllText($probe, "x")
        Remove-Item -Path $probe -Force -ErrorAction SilentlyContinue
        return $true
    } catch {
        return $false
    }
}

function Ensure-LocalCodeSigningCert {
    param([string]$Subject = "CN=Sodium Local UIAccess")

    $cert = Get-ChildItem Cert:\LocalMachine\My |
        Where-Object {
            $_.Subject -eq $Subject -and
            $_.HasPrivateKey -and
            $_.NotAfter -gt (Get-Date).AddDays(7) -and
            ($_.EnhancedKeyUsageList.ObjectId -contains "1.3.6.1.5.5.7.3.3")
        } |
        Sort-Object NotAfter -Descending |
        Select-Object -First 1

    if (-not $cert) {
        Write-Host "`nCreating local code-signing certificate ($Subject)..." -ForegroundColor Cyan
        $cert = New-SelfSignedCertificate `
            -Type CodeSigningCert `
            -Subject $Subject `
            -CertStoreLocation "Cert:\LocalMachine\My" `
            -NotAfter (Get-Date).AddYears(10)
    } else {
        Write-Host "`nReusing existing code-signing certificate ($($cert.Thumbprint))." -ForegroundColor DarkGray
    }

    $tempCer = Join-Path $Env:TEMP ("sodium-uiaccess-" + $cert.Thumbprint + ".cer")
    try {
        Export-Certificate -Cert $cert -FilePath $tempCer -Force | Out-Null
        foreach ($store in @("Cert:\LocalMachine\Root", "Cert:\LocalMachine\TrustedPublisher")) {
            $existing = Get-ChildItem $store | Where-Object { $_.Thumbprint -eq $cert.Thumbprint }
            if (-not $existing) {
                Write-Host "  Trusting certificate in $store..." -ForegroundColor Cyan
                Import-Certificate -FilePath $tempCer -CertStoreLocation $store | Out-Null
            }
        }
    } finally {
        Remove-Item -Path $tempCer -Force -ErrorAction SilentlyContinue
    }

    return $cert
}

$TempClone = $null
$RepoRoot = $null
$ScriptDir = if ($PSScriptRoot) {
    $PSScriptRoot
} elseif ($MyInvocation.MyCommand.Path) {
    Split-Path -Parent $MyInvocation.MyCommand.Path
} else {
    $null
}
if ($ScriptDir -and (Test-Path (Join-Path $ScriptDir "Cargo.toml"))) {
    $RepoRoot = $ScriptDir
} elseif ((Test-Path (Join-Path (Get-Location).Path "Cargo.toml")) -and ((Get-Content (Join-Path (Get-Location).Path "Cargo.toml") -Raw) -match 'apps/sodium-terminal')) {
    $RepoRoot = (Get-Location).Path
} else {
    $TempClone = Join-Path $Env:TEMP ("sodium-install-" + [guid]::NewGuid().ToString("N"))
    New-Item -ItemType Directory -Force -Path $TempClone | Out-Null
    Write-Host "Downloading sodium source from GitHub (Hexadecimall/sodium)..." -ForegroundColor Cyan
    if (Get-Command git -ErrorAction SilentlyContinue) {
        git clone --depth 1 https://github.com/Hexadecimall/sodium.git (Join-Path $TempClone "sodium")
        if ($LASTEXITCODE -ne 0) { throw "git clone failed" }
        $RepoRoot = Join-Path $TempClone "sodium"
    } else {
        $ZipPath = Join-Path $TempClone "sodium.zip"
        Invoke-WebRequest -Uri "https://github.com/Hexadecimall/sodium/archive/refs/heads/main.zip" -OutFile $ZipPath -UseBasicParsing
        Expand-Archive -Path $ZipPath -DestinationPath $TempClone -Force
        $RepoRoot = Join-Path $TempClone "sodium-main"
    }
}
$ManifestPath = Join-Path $RepoRoot "Cargo.toml"
if (-not (Test-Path $ManifestPath)) {
    throw "Could not find Cargo.toml at $ManifestPath."
}
$IsElevated = Test-Admin
$SystemInstallDir = Join-Path $Env:ProgramFiles "Sodium"

if ($UiAccess -and -not $IsElevated -and -not (Test-DirWritable $SystemInstallDir)) {
    throw "-UiAccess requires write access to $SystemInstallDir and access to the local signing certificate."
}

if ($IsElevated) {
    # Elevated always wins - skip the write-test and just go system-wide.
    $UseSystemWide = $true
    Write-Host "Running elevated - installing system-wide." -ForegroundColor Cyan
} else {
    $UseSystemWide = Test-DirWritable $SystemInstallDir
    if ($UseSystemWide) {
        Write-Host "Program Files is writable for your account - installing system-wide (no elevation needed)." -ForegroundColor Cyan
    } else {
        Write-Host "Program Files isn't writable without elevation - installing just for you instead." -ForegroundColor Cyan
        Write-Host "(Re-run as Administrator if you specifically want a system-wide install.)" -ForegroundColor DarkGray
    }
}

if ($UseSystemWide) {
    $InstallDir = $SystemInstallDir
    if ($IsElevated) {
        $StartMenuDir = Join-Path $Env:ProgramData "Microsoft\Windows\Start Menu\Programs\Sodium"
        $PathScope = "Machine"
    } else {
        $StartMenuDir = Join-Path $Env:APPDATA "Microsoft\Windows\Start Menu\Programs\Sodium"
        $PathScope = "User"
    }
} else {
    $InstallDir = Join-Path $Env:LOCALAPPDATA "Sodium"
    $StartMenuDir = Join-Path $Env:APPDATA "Microsoft\Windows\Start Menu\Programs\Sodium"
    $PathScope = "User"
}

$BinDir = Join-Path $InstallDir "bin"
New-Item -ItemType Directory -Force -Path $BinDir | Out-Null
New-Item -ItemType Directory -Force -Path $StartMenuDir | Out-Null

Write-Host "`nInstalling to $InstallDir" -ForegroundColor Cyan

function Test-RustcMinVersion {
    $out = (& rustc --version 2>$null)
    if ($out -match 'rustc\s+(\d+)\.(\d+)\.') {
        $maj = [int]$Matches[1]
        $min = [int]$Matches[2]
        return ($maj -gt 1) -or ($maj -eq 1 -and $min -ge 100)
    }
    return $false
}

if (-not (Test-RustcMinVersion)) {
    $cur = (& rustc --version 2>$null)
    Write-Host "Detected '$cur' - Sodium requires Rust 1.100.0+ (for gpui 0.3)." -ForegroundColor Yellow
    if (Get-Command rustup -ErrorAction SilentlyContinue) {
        Write-Host "Updating Rust toolchain via rustup..." -ForegroundColor Cyan
        & rustup update stable --no-self-update
        if ($LASTEXITCODE -ne 0) {
            Write-Host "Standard rustup update failed - retrying with default profile..." -ForegroundColor Yellow
            & rustup toolchain install stable --profile default --force --no-self-update
        }
        if (-not (Test-RustcMinVersion)) {
            $env:RUSTUP_TOOLCHAIN = "stable"
        }
    }
    if (-not (Test-RustcMinVersion)) {
        throw "rustc 1.100.0+ is required (found '$(& rustc --version 2>$null)'). Run 'rustup update stable' and retry."
    }
}

$PrevDotNetDir = [System.IO.Directory]::GetCurrentDirectory()
Push-Location $RepoRoot
[System.IO.Directory]::SetCurrentDirectory($RepoRoot)
try {
    if ($TerminalOnly) {
        $termArgs = @("build", "--release", "--manifest-path", $ManifestPath, "-p", "sodium-terminal", "-p", "sodium-cli")
        if ($UiAccess) { $termArgs += @("--features", "sodium-terminal/uiaccess") }
        Write-Host "`nBuilding sodium-terminal + sodium CLI (release$(if ($UiAccess) { ', uiaccess' }))..." -ForegroundColor Cyan
        & cargo @termArgs
        if ($LASTEXITCODE -ne 0) { throw "cargo build failed" }
    } elseif ($UiAccess) {
        Write-Host "`nBuilding sodium workspace (release)..." -ForegroundColor Cyan
        cargo build --release --manifest-path $ManifestPath --workspace --exclude sodium-terminal
        if ($LASTEXITCODE -ne 0) { throw "cargo build failed" }
        Write-Host "`nBuilding sodium-terminal (release, uiaccess)..." -ForegroundColor Cyan
        cargo build --release --manifest-path $ManifestPath -p sodium-terminal --features uiaccess
        if ($LASTEXITCODE -ne 0) { throw "cargo build (uiaccess) failed" }
    } else {
        Write-Host "`nBuilding sodium (release, whole workspace)..." -ForegroundColor Cyan
        cargo build --release --manifest-path $ManifestPath --workspace
        if ($LASTEXITCODE -ne 0) { throw "cargo build failed" }
    }
} finally {
    [System.IO.Directory]::SetCurrentDirectory($PrevDotNetDir)
    Pop-Location
}

$ReleaseDir = Join-Path $RepoRoot "target\release"
$WorkspaceBins = @("sodium-terminal.exe", "sodium.exe", "ls.exe", "cat.exe", "pwd.exe", "echo.exe", "cp.exe", "mv.exe", "rm.exe")
if ($TerminalOnly) {
    $Exes = @("sodium-terminal.exe", "sodium.exe") |
        ForEach-Object { Join-Path $ReleaseDir $_ } |
        Where-Object { Test-Path $_ } |
        ForEach-Object { Get-Item $_ }
} else {
    $Exes = $WorkspaceBins |
        ForEach-Object { Join-Path $ReleaseDir $_ } |
        Where-Object { Test-Path $_ } |
        ForEach-Object { Get-Item $_ }
}

if ($Exes.Count -eq 0) {
    throw "No .exe files found in $ReleaseDir - did the build succeed?"
}

Write-Host "`nInstalling $($Exes.Count) binaries to $BinDir ..." -ForegroundColor Cyan
# Ask any running single-instance Sodium daemon to quit cleanly first (works
# even when Sodium is running with uiAccess="true" and this shell isn't admin!),
# then fall back to Stop-Process if any older instance is still alive.
$TerminalExe = Join-Path $BinDir "sodium-terminal.exe"
$running = Get-Process -Name "sodium-terminal" -ErrorAction SilentlyContinue
if ($running) {
    Write-Host "  Stopping $($running.Count) running sodium-terminal instance(s)..." -ForegroundColor DarkGray
    if (Test-Path $TerminalExe) {
        try {
            Start-Process -FilePath $TerminalExe -ArgumentList "--quit" -WindowStyle Hidden -Wait -ErrorAction SilentlyContinue
            $running | Wait-Process -Timeout 2 -ErrorAction SilentlyContinue
        } catch {}
    }
    $still = Get-Process -Name "sodium-terminal" -ErrorAction SilentlyContinue
    if ($still) {
        $still | Stop-Process -Force -ErrorAction SilentlyContinue
        $still | Wait-Process -Timeout 5 -ErrorAction SilentlyContinue
    }
}
foreach ($exe in $Exes) {
    Copy-Item -Path $exe.FullName -Destination $BinDir -Force
    Write-Host "  + $($exe.Name)"
}

if ($UiAccess) {
    if (-not (Test-Path $TerminalExe)) {
        throw "Expected $TerminalExe to exist before signing."
    }
    $cert = Ensure-LocalCodeSigningCert
    Write-Host "`nSigning $TerminalExe for UIAccess..." -ForegroundColor Cyan
    $sig = Set-AuthenticodeSignature -FilePath $TerminalExe -Certificate $cert -HashAlgorithm SHA256
    if ($sig.Status -ne "Valid") {
        throw "Authenticode signing failed: $($sig.Status) - $($sig.StatusMessage)"
    }
    Write-Host "  Signed OK (Status: $($sig.Status), Thumbprint: $($cert.Thumbprint))" -ForegroundColor Green
}

$IconSrc = Join-Path $RepoRoot "assets\logo.ico"
$IconDest = Join-Path $InstallDir "logo.ico"
if (Test-Path $IconSrc) {
    Copy-Item -Path $IconSrc -Destination $IconDest -Force
}

# --- PATH (preserving REG_EXPAND_SZ) ---
$regRoot = if ($PathScope -eq "Machine") { [Microsoft.Win32.Registry]::LocalMachine } else { [Microsoft.Win32.Registry]::CurrentUser }
$regSub  = if ($PathScope -eq "Machine") { "SYSTEM\CurrentControlSet\Control\Session Manager\Environment" } else { "Environment" }
$envKey  = $regRoot.OpenSubKey($regSub, $true)
if ($envKey) {
    try {
        $rawPath = $envKey.GetValue("Path", "", [Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames)
        $normBin = $BinDir.TrimEnd('\')
        $already = ($rawPath -split ';') | Where-Object { $_ -and ($_.TrimEnd('\') -ieq $normBin) }
        if (-not $already) {
            Write-Host "`nAdding $BinDir to the $PathScope PATH..." -ForegroundColor Cyan
            $newRaw = if ($rawPath) { "$rawPath;$BinDir" } else { $BinDir }
            $envKey.SetValue("Path", $newRaw, [Microsoft.Win32.RegistryValueKind]::ExpandString)
            $Env:Path = "$Env:Path;$BinDir"
        } else {
            Write-Host "`n$BinDir already on the $PathScope PATH." -ForegroundColor DarkGray
        }
    } finally {
        $envKey.Close()
    }
}

# --- Start Menu shortcut, clean old shim, and Explorer "Open in Sodium" menu ---
if (Test-Path $TerminalExe) {
    # Remove legacy sodium.cmd shim now that native sodium.exe is installed!
    $OldShim = Join-Path $BinDir "sodium.cmd"
    if (Test-Path $OldShim) {
        Remove-Item -Path $OldShim -Force -ErrorAction SilentlyContinue
    }

    # Explorer right-click "Open in Sodium" (per-user HKCU, zero admin needed).
    $IconForMenu = if (Test-Path $IconDest) { $IconDest } else { $TerminalExe }
    foreach ($menuKey in @(
        "HKCU:\Software\Classes\Directory\Background\shell\Sodium",
        "HKCU:\Software\Classes\Directory\shell\Sodium"
    )) {
        New-Item -Path "$menuKey\command" -Force | Out-Null
        Set-ItemProperty -Path $menuKey -Name "(Default)" -Value "Open in Sodium"
        Set-ItemProperty -Path $menuKey -Name "Icon" -Value $IconForMenu
        Set-ItemProperty -Path "$menuKey\command" -Name "(Default)" -Value "`"$TerminalExe`" --dir `"%V`""
    }
    Write-Host "  Registered Explorer right-click 'Open in Sodium' menu." -ForegroundColor Green

    Write-Host "`nCreating Start Menu shortcut..." -ForegroundColor Cyan
    $Shell = New-Object -ComObject WScript.Shell
    $Shortcut = $Shell.CreateShortcut((Join-Path $StartMenuDir "Sodium.lnk"))
    $Shortcut.TargetPath = $TerminalExe
    $Shortcut.WorkingDirectory = $BinDir
    $Shortcut.Description = "Sodium - a ghostty-class native terminal"
    if (Test-Path $IconDest) {
        $Shortcut.IconLocation = "$IconDest,0"
    } else {
        $Shortcut.IconLocation = "$TerminalExe,0"
    }
    $Shortcut.Save()
    Write-Host "  Search 'Sodium' in the Start Menu to launch it." -ForegroundColor Green

    # If installing system-wide (elevated), remove any stale per-user Start Menu shortcut
    # and per-user install dir so Start Menu / PATH never launch an outdated copy.
    if ($UseSystemWide) {
        if ($IsElevated) {
            $OldUserMenu = Join-Path $Env:APPDATA "Microsoft\Windows\Start Menu\Programs\Sodium"
            if (Test-Path $OldUserMenu) {
                Remove-Item -Path $OldUserMenu -Recurse -Force -ErrorAction SilentlyContinue
                Write-Host "  Removed stale per-user Start Menu shortcut." -ForegroundColor DarkGray
            }
        }
        $OldUserDir = Join-Path $Env:LOCALAPPDATA "Sodium"
        if (Test-Path $OldUserDir) {
            Remove-Item -Path $OldUserDir -Recurse -Force -ErrorAction SilentlyContinue
            Write-Host "  Removed stale per-user install at $OldUserDir." -ForegroundColor DarkGray
        }
        $UserPath = [Environment]::GetEnvironmentVariable("Path", "User")
        if ($UserPath) {
            $OldUserBin = Join-Path $OldUserDir "bin"
            $filtered = ($UserPath -split ';') | Where-Object { $_ -and ($_.TrimEnd('\') -ne $OldUserBin.TrimEnd('\')) }
            $newUserPath = $filtered -join ';'
            if ($newUserPath -ne $UserPath) {
                [Environment]::SetEnvironmentVariable("Path", $newUserPath, "User")
                Write-Host "  Cleaned stale $OldUserBin from User PATH." -ForegroundColor DarkGray
            }
        }
    }
} else {
    Write-Host "`nsodium-terminal.exe not found - skipping Start Menu shortcut." -ForegroundColor Yellow
}

if ($Launch -and (Test-Path $TerminalExe)) {
    Write-Host "`nLaunching $TerminalExe ..." -ForegroundColor Cyan
    # Launch via explorer.exe so an elevated installer spawns Sodium as the
    # normal desktop user (asInvoker + uiAccess) rather than as Administrator.
    Start-Process -FilePath "explorer.exe" -ArgumentList "`"$TerminalExe`""
}

if ($TempClone -and (Test-Path $TempClone)) {
    Remove-Item -Path $TempClone -Recurse -Force -ErrorAction SilentlyContinue
}

Write-Host "`nDone. Open a new terminal window for the updated PATH to take effect." -ForegroundColor Green
