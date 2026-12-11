param([Parameter(Mandatory)] [string] $SetupPath)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

$setup = (Resolve-Path -LiteralPath $SetupPath).ProviderPath
$dataDir = Join-Path ([Environment]::GetFolderPath('LocalApplicationData')) 'AndroidUSBTray'
$shortcut = Join-Path ([Environment]::GetFolderPath('Programs')) 'Android USB Tray.lnk'
$runKeyPath = 'Software\Microsoft\Windows\CurrentVersion\Run'
$runKey = "HKCU:\$runKeyPath"
$runValue = 'Android USB Tray'

function Get-SignInEntry {
    $key = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey($runKeyPath)
    if ($key) {
        try { $key.GetValue($runValue) } finally { $key.Dispose() }
    }
}

if ((Test-Path -LiteralPath $dataDir) -or (Test-Path -LiteralPath $shortcut) -or
    ($null -ne (Get-SignInEntry)) -or
    (Get-Process android-usb-tray -ErrorAction SilentlyContinue)) {
    throw 'The installer smoke test requires a Windows profile without Android USB Tray data or a running tray.'
}

Add-Type @'
using System;
using System.Runtime.InteropServices;

public static class TrayWindow
{
    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    private static extern IntPtr FindWindow(string className, string windowName);

    [DllImport("user32.dll")]
    private static extern uint GetWindowThreadProcessId(IntPtr window, out int processId);

    [DllImport("user32.dll")]
    private static extern IntPtr GetWindowDpiAwarenessContext(IntPtr window);

    [DllImport("user32.dll")]
    private static extern bool AreDpiAwarenessContextsEqual(IntPtr first, IntPtr second);

    public static bool IsPerMonitorV2()
    {
        var window = FindWindow("AndroidUsbTray.NotificationWindow", null);
        return AreDpiAwarenessContextsEqual(GetWindowDpiAwarenessContext(window), new IntPtr(-4));
    }

    public static int ProcessId()
    {
        GetWindowThreadProcessId(FindWindow("AndroidUsbTray.NotificationWindow", null), out int processId);
        return processId;
    }
}
'@

$root = New-Item -ItemType Directory -Path (Join-Path ([IO.Path]::GetTempPath()) "aut-install-test-$([Guid]::NewGuid())")
$installDir = Join-Path $root.FullName 'Installed AUT'
$exe = Join-Path $installDir 'android-usb-tray.exe'
$uninstaller = Join-Path $installDir 'unins000.exe'
$apk = Join-Path $dataDir 'android-usb-tray-vpn.apk'
$config = Join-Path $dataDir 'config.toml'
$tray = $null
$silentArguments = '/VERYSILENT /SUPPRESSMSGBOXES /NORESTART'
$loginCommand = '"{0}" --config "{1}"' -f $exe, $config
$portableCommand = '"{0}\Portable\android-usb-tray.exe" --config "{0}\Portable\config.toml"' -f $root.FullName

function Invoke-Installer([string] $File, [string] $Arguments) {
    $process = Start-Process -FilePath $File -ArgumentList $Arguments -Wait -PassThru
    if ($process.ExitCode -ne 0) {
        throw "$([IO.Path]::GetFileName($File)) exited with status $($process.ExitCode)."
    }
}

function Start-InstalledTray {
    $start = [Diagnostics.ProcessStartInfo]::new($exe)
    $start.WorkingDirectory = $installDir
    $start.UseShellExecute = $false
    # Keep the test independent of a connected phone or an installed adb.
    $start.Environment['PATH'] = Join-Path $env:SystemRoot 'System32'
    [Diagnostics.Process]::Start($start)
}

function Wait-ForTrayWindow([Diagnostics.Process] $Process) {
    $deadline = [DateTime]::UtcNow.AddSeconds(8)
    do {
        if ($Process.HasExited) { throw 'The installed tray process exited before its window appeared.' }
        if ([TrayWindow]::ProcessId() -eq $Process.Id) {
            if ([Environment]::OSVersion.Version.Build -ge 15063 -and ![TrayWindow]::IsPerMonitorV2()) {
                throw 'The installed tray window is missing Per-Monitor V2 DPI awareness.'
            }
            return
        }
        Start-Sleep -Milliseconds 100
    } while ([DateTime]::UtcNow -lt $deadline)
    throw 'The installed tray window did not appear.'
}

try {
    $installArguments = "$silentArguments /DIR=`"$installDir`""
    Invoke-Installer $setup $installArguments
    foreach ($path in @($exe, $uninstaller, $apk, $shortcut)) {
        if (!(Test-Path -LiteralPath $path -PathType Leaf)) { throw "Installation omitted $path" }
    }
    if ($null -ne (Get-SignInEntry)) {
        throw 'Installation unexpectedly enabled sign-in startup.'
    }
    $tray = Start-InstalledTray
    Wait-ForTrayWindow $tray
    Add-Content -LiteralPath $config -Value '# Keep this setting across upgrades.'
    $configHash = (Get-FileHash -LiteralPath $config).Hash
    if (!(Test-Path -LiteralPath $runKey)) { New-Item -Path $runKey | Out-Null }
    Set-ItemProperty -LiteralPath $runKey -Name $runValue -Value $loginCommand

    Invoke-Installer $setup $installArguments
    if (!$tray.HasExited -or (Get-FileHash -LiteralPath $config).Hash -ne $configHash -or
        (Get-SignInEntry) -ne $loginCommand) {
        throw 'Upgrade did not stop the tray or preserve settings and sign-in startup.'
    }

    $tray = Start-InstalledTray
    Wait-ForTrayWindow $tray
    Invoke-Installer $uninstaller $silentArguments
    if (!$tray.HasExited -or (Test-Path -LiteralPath $exe) -or (Test-Path -LiteralPath $apk) -or
        (Test-Path -LiteralPath $shortcut) -or (Get-FileHash -LiteralPath $config).Hash -ne $configHash -or
        ($null -ne (Get-SignInEntry))) {
        throw 'Uninstall did not stop the tray, remove its files and sign-in entry, or preserve settings.'
    }

    Invoke-Installer $setup $installArguments
    Set-ItemProperty -LiteralPath $runKey -Name $runValue -Value $portableCommand
    Invoke-Installer $uninstaller $silentArguments
    if ((Get-SignInEntry) -ne $portableCommand) {
        throw 'Uninstall removed or changed a portable sign-in entry.'
    }
    Write-Output 'Install, running-tray upgrade, and uninstall smoke checks passed.'
} finally {
    if ($tray -and !$tray.HasExited) {
        Stop-Process -InputObject $tray -ErrorAction SilentlyContinue
        $null = $tray.WaitForExit(5000)
    }
    if (Test-Path -LiteralPath $uninstaller) {
        Invoke-Installer $uninstaller $silentArguments
    }
    if ((Get-SignInEntry) -in $loginCommand, $portableCommand) {
        Remove-ItemProperty -LiteralPath $runKey -Name $runValue
    }
    Remove-Item -LiteralPath $config, (Join-Path $dataDir 'android-usb-tray.log') -ErrorAction SilentlyContinue
    # Delete only the empty directories created by the test.
    if ([IO.Directory]::Exists($dataDir)) { [IO.Directory]::Delete($dataDir, $false) }
    if ([IO.Directory]::Exists($installDir)) { [IO.Directory]::Delete($installDir, $false) }
    [IO.Directory]::Delete($root.FullName, $false)
}
