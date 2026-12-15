# Builds daemon + UI (release), packs the Stream Deck plugin and compiles the Inno Setup installer.
# Output: installer\Output\HWAX-Setup-<version>.exe
$ErrorActionPreference = 'Continue'  # PS 5.1 turns native stderr into errors under 'Stop'; exit codes are checked instead
$root = Split-Path $PSScriptRoot -Parent
$version = (Select-String -Path "$root\Cargo.toml" -Pattern '^version\s*=\s*"([^"]+)"').Matches[0].Groups[1].Value
$iscc = @("$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe", "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe") | Where-Object { Test-Path $_ } | Select-Object -First 1
if (-not $iscc) { throw 'ISCC.exe not found: winget install JRSoftware.InnoSetup' }
# Optional code signing: set HWAX_SIGN_THUMBPRINT to the SHA-1 thumbprint of a code-signing certificate in the
# user certificate store (removes the "Unknown publisher" SmartScreen prompt). Unset = unsigned build.
function Sign([string[]]$files) {
    if (-not $env:HWAX_SIGN_THUMBPRINT) { return }
    $st = Get-ChildItem "${env:ProgramFiles(x86)}\Windows Kits\10\bin\*\x64\signtool.exe" -ErrorAction SilentlyContinue | Sort-Object FullName | Select-Object -Last 1
    if (-not $st) { throw "signtool.exe not found (Windows SDK)" }
    & $st.FullName sign /sha1 $env:HWAX_SIGN_THUMBPRINT /fd sha256 /tr http://timestamp.digicert.com /td sha256 $files
    if ($LASTEXITCODE) { throw "signing failed" }
}

Push-Location $root
try {
    # Distribution build: strip local paths (user profile, checkout dir) from panic/debug strings in the exes.
    # Separate target dir so dev builds are not invalidated by the different RUSTFLAGS.
    $env:CARGO_TARGET_DIR = "$root\target\dist"
    # CARGO_ENCODED_RUSTFLAGS (0x1F-separated): RUSTFLAGS would split the paths on spaces.
    $env:CARGO_ENCODED_RUSTFLAGS = "--remap-path-prefix=$env:USERPROFILE=~" + [char]0x1f + "--remap-path-prefix=$root=hwax"
    # Separate builds: a joint build unifies dependency features differently and relinks both exes.
    foreach ($p in 'hwax-daemon', 'hwax-ui') {
        cargo build -q --release -p $p 2>&1 | Out-Host
        if ($LASTEXITCODE) { throw "cargo build $p failed (if the HWAX service runs from target\release, stop it first)" }
    }

    Sign "$root\target\dist\release\hwax-daemon.exe", "$root\target\dist\release\hwax.exe"
    Remove-Item Env:CARGO_ENCODED_RUSTFLAGS, Env:CARGO_TARGET_DIR
    Push-Location streamdeck-plugin
    npm run build
    if ($LASTEXITCODE) { throw 'plugin build failed' }
    New-Item -ItemType Directory -Force "$PSScriptRoot\build" | Out-Null
    npx streamdeck pack com.hwax.monitor.sdPlugin --output ..\installer\build --version $version --force --no-update-check --no-file-list
    if ($LASTEXITCODE) { throw 'streamdeck pack failed' }
    Pop-Location

    & $iscc /Qp "/DAppVersion=$version" "$PSScriptRoot\hwax.iss"
    if ($LASTEXITCODE) { throw 'ISCC failed' }
    Sign "$PSScriptRoot\Output\HWAX-Setup-$version.exe"
    Get-Item "$PSScriptRoot\Output\HWAX-Setup-$version.exe" | Select-Object Name, @{n = 'MB'; e = { [math]::Round($_.Length / 1MB, 2) } }
}
finally { Pop-Location }
