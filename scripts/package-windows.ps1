param(
    [Parameter(Mandatory)]
    [ValidatePattern('^\d+\.\d+\.\d+$')]
    [string]$Version,
    [switch]$SmokeTest
)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$dist = Join-Path $root 'dist'
New-Item -Path $dist -ItemType Directory -Force | Out-Null
$nsis = Join-Path ${env:ProgramFiles(x86)} 'NSIS\makensis.exe'
if (-not (Test-Path -LiteralPath $nsis)) {
    $nsis = (Get-Command makensis -ErrorAction SilentlyContinue).Source
    if (-not $nsis) { throw 'Install NSIS and make makensis available on PATH.' }
}
& $nsis '/WX' "/DAPP_VERSION=$Version" (Join-Path $root 'packaging\windows.nsi')
if ($LASTEXITCODE -ne 0) { throw "NSIS exited with code $LASTEXITCODE" }

if ($SmokeTest) {
    $install = Join-Path ([IO.Path]::GetTempPath()) "Player 2 NPC $([guid]::NewGuid())"
    $setup = Join-Path $dist "Player2NPC-v$Version-Setup-x64.exe"
    $uninstaller = Join-Path $install 'Uninstall.exe'
    $key = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\Player 2 NPC'
    $shortcuts = @(
        foreach ($folder in 'DesktopDirectory', 'Programs') {
            Join-Path ([Environment]::GetFolderPath($folder)) 'Player 2 NPC.lnk'
        }
    )
    if (Test-Path -LiteralPath $key) { throw 'Run the smoke test on a fresh Windows user profile.' }
    foreach ($shortcut in $shortcuts) {
        if (Test-Path -LiteralPath $shortcut) { throw "Shortcut already exists at $shortcut" }
    }

    function Invoke-SmokeProcess($File, $Arguments) {
        $process = Start-Process -FilePath $File -ArgumentList $Arguments -PassThru
        if (-not $process.WaitForExit(60000)) {
            $process.Kill()
            throw "$File timed out"
        }
        if ($process.ExitCode -ne 0) { throw "$File exited with code $($process.ExitCode)" }
    }

    try {
        foreach ($attempt in 1..2) {
            Invoke-SmokeProcess $setup "/S /D=$install"
            $entry = Get-ItemProperty -LiteralPath $key
            if ($entry.DisplayVersion -ne $Version -or $entry.InstallLocation -ne $install) {
                throw 'Unexpected uninstall registration'
            }
            foreach ($file in 'player2_npc.exe', 'player2_npc.hmod', 'LICENSE', 'Uninstall.exe') {
                if (-not (Test-Path -LiteralPath (Join-Path $install $file) -PathType Leaf)) {
                    throw "Installer omitted $file"
                }
            }
            foreach ($shortcut in $shortcuts) {
                if (-not (Test-Path -LiteralPath $shortcut -PathType Leaf)) {
                    throw "Installer omitted shortcut $shortcut"
                }
            }
            $mod = 'player2_npc.hmod'
            $sourceMod = Join-Path $root "mod\target\horizon-mod\$mod"
            if ((Get-FileHash $sourceMod).Hash -ne (Get-FileHash (Join-Path $install $mod)).Hash) {
                throw 'Installed Horizon mod differs from the build'
            }
            Invoke-SmokeProcess (Join-Path $install 'player2_npc.exe') '--version'
        }
    } finally {
        if (Test-Path -LiteralPath $uninstaller) {
            Invoke-SmokeProcess $uninstaller "/S _?=$install"
            # NSIS leaves its caller-owned executable in place when _?= is used.
            Remove-Item -LiteralPath $uninstaller
            if (@(Get-ChildItem -LiteralPath $install -Force).Count -ne 0) {
                throw 'Uninstaller left files in the installation directory'
            }
            Remove-Item -LiteralPath $install
        }
        if (Test-Path -LiteralPath $key) { throw 'Uninstaller left its registry entry' }
        foreach ($shortcut in $shortcuts) {
            if (Test-Path -LiteralPath $shortcut) { throw "Uninstaller left shortcut $shortcut" }
        }
    }
}
