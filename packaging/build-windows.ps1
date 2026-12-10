param(
    [string] $ApkPath = (Join-Path $PSScriptRoot '../android/out/android-usb-tray-vpn.apk'),
    [string] $OutputDir = (Join-Path $PSScriptRoot '../target/windows-packages'),
    [string] $InnoSetup,
    [switch] $ReleasePackage
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

if ($ReleasePackage -and !$PSBoundParameters.ContainsKey('ApkPath')) {
    throw 'Pass -ApkPath with the officially signed APK for a release package.'
}

if (!$InnoSetup) {
    $compiler = Get-Command ISCC.exe -ErrorAction SilentlyContinue
    $InnoSetup = if ($compiler) { $compiler.Source } else {
        Join-Path ${env:ProgramFiles(x86)} 'Inno Setup 6/ISCC.exe'
    }
}
if (!(Test-Path -LiteralPath $InnoSetup -PathType Leaf)) {
    throw 'Install Inno Setup 6 or pass -InnoSetup with the path to ISCC.exe.'
}
if (!(Test-Path -LiteralPath $ApkPath -PathType Leaf)) {
    throw 'Build the companion APK first or pass -ApkPath with the path to a signed APK.'
}
$InnoSetup = (Resolve-Path -LiteralPath $InnoSetup).ProviderPath
$ApkPath = (Resolve-Path -LiteralPath $ApkPath).ProviderPath
$OutputDir = (New-Item -ItemType Directory -Force -Path $OutputDir).FullName
$repo = Split-Path -Parent $PSScriptRoot
$target = 'x86_64-pc-windows-msvc'

Push-Location -LiteralPath $repo
try {
    $metadataJson = cargo metadata --no-deps --locked --format-version 1
    if ($LASTEXITCODE -ne 0) { throw "cargo metadata failed (exit $LASTEXITCODE)." }
    $metadata = $metadataJson | ConvertFrom-Json
    $version = ($metadata.packages | Where-Object name -eq 'android-usb-tray').version
    if ($version -notmatch '^\d+\.\d+\.\d+$') {
        throw "Expected a three-part version for the Windows package, got '$version'."
    }
    $name = "android-usb-tray-$version-windows-x64"
    if (!$ReleasePackage) { $name += '-debug' }

    cargo build --release --locked -p android-usb-tray --target $target
    if ($LASTEXITCODE -ne 0) { throw "cargo build failed (exit $LASTEXITCODE)." }
} finally {
    Pop-Location
}

$stage = New-Item -ItemType Directory -Path (Join-Path ([IO.Path]::GetTempPath()) "aut-package-$([Guid]::NewGuid())")
try {
    $payload = New-Item -ItemType Directory -Path (Join-Path $stage.FullName 'payload')
    $licenses = New-Item -ItemType Directory -Path (Join-Path $payload.FullName 'licenses')
    $exe = Join-Path $metadata.target_directory "$target/release/android-usb-tray.exe"
    Copy-Item -LiteralPath $exe -Destination $payload.FullName
    Copy-Item -LiteralPath $ApkPath -Destination (Join-Path $payload.FullName 'android-usb-tray-vpn.apk')
    Copy-Item -LiteralPath (Join-Path $repo 'crates/relay/LICENSE') -Destination (Join-Path $licenses.FullName 'gnirehtet-relay.txt')
    Copy-Item -LiteralPath (Join-Path $repo 'android/LICENSE-gnirehtet') -Destination (Join-Path $licenses.FullName 'gnirehtet-android.txt')

    & $InnoSetup "/DProductVersion=$version" "/DPackageName=$name" "/DPayloadDir=$($payload.FullName)" `
        "/O$($stage.FullName)" (Join-Path $PSScriptRoot 'android-usb-tray.iss')
    if ($LASTEXITCODE -ne 0) { throw "Inno Setup failed (exit $LASTEXITCODE)." }

    $launcher = @(
        '@echo off',
        'start "" "%~dp0android-usb-tray.exe" --config "%~dp0config.toml"'
    )
    Set-Content -LiteralPath (Join-Path $payload.FullName 'Start Android USB Tray.cmd') -Value $launcher -Encoding ascii
    Set-Content -LiteralPath (Join-Path $payload.FullName 'config.toml') -Value '# Android USB Tray settings' -Encoding ascii
    $setup = Join-Path $stage.FullName "$name-setup.exe"
    $zip = Join-Path $stage.FullName "$name-portable.zip"
    Compress-Archive -Path (Join-Path $payload.FullName '*') -DestinationPath $zip
    $checksums = foreach ($file in @($setup, $zip)) {
        "$((Get-FileHash -LiteralPath $file -Algorithm SHA256).Hash.ToLowerInvariant())  $([IO.Path]::GetFileName($file))"
    }
    $checksumsPath = Join-Path $stage.FullName "$name-sha256.txt"
    Set-Content -LiteralPath $checksumsPath -Value $checksums -Encoding ascii
    Copy-Item -LiteralPath $setup, $zip, $checksumsPath -Destination $OutputDir -Force -PassThru
} finally {
    $temp = [IO.Path]::GetFullPath([IO.Path]::GetTempPath()).TrimEnd('\') + '\'
    if ($stage.FullName.StartsWith($temp, [StringComparison]::OrdinalIgnoreCase) -and
        $stage.Name -match '^aut-package-[0-9a-f-]{36}$') {
        Remove-Item -LiteralPath $stage.FullName -Recurse -Force
    }
}
