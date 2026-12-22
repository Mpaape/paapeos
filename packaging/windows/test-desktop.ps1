# Installs the desktop client's MSI, starts the program from the Start menu's
# shortcut, removes the package and checks that nothing of it is left. As
# administrator, on a computer that may be changed.
#   test-desktop.ps1 <file.msi> <version>
param([Parameter(Mandatory)][string]$Msi, [Parameter(Mandatory)][string]$Version)
$ErrorActionPreference = 'Stop'
$Msi = (Resolve-Path $Msi).Path
$dir = Join-Path $env:ProgramFiles 'paapeOS Desktop'
$exe = Join-Path $dir 'paapeos-desktop.exe'
$shortcut = Join-Path $env:ProgramData 'Microsoft\Windows\Start Menu\Programs\paapeOS.lnk'

function Invoke-Msi([string]$Do) {
    $log = Join-Path ([IO.Path]::GetTempPath()) "paapeos-desktop$($Do.Replace('/', '-')).log"
    $p = Start-Process msiexec.exe -Wait -PassThru -ArgumentList $Do, "`"$Msi`"", '/qn', '/norestart', '/l*v', "`"$log`""
    if ($p.ExitCode) { Get-Content $log -Tail 50; throw "msiexec $Do`: $($p.ExitCode)" }
}
function Get-Listed {
    Get-ItemProperty 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\*' |
        Where-Object { $_.PSObject.Properties['DisplayName'] -and $_.DisplayName -eq 'paapeOS desktop' }
}

Invoke-Msi '/i'
# A program with a window: its output is read through a pipe.
$said = (& $exe --version | Out-String).Trim()
if ($said -ne "paapeos-desktop $Version") { throw "--version said '$said'" }
# The C runtime is inside the program: a new Windows does not have it.
if ([Text.Encoding]::ASCII.GetString([IO.File]::ReadAllBytes($exe)) -match 'VCRUNTIME140') { throw 'the program needs the Visual C++ runtime' }
if (-not (Get-Listed)) { throw 'the package is not among the installed applications' }
if (-not (Test-Path $shortcut)) { throw "there is no $shortcut" }
$link = (New-Object -ComObject WScript.Shell).CreateShortcut($shortcut)
if ($link.TargetPath -ne $exe) { throw "the shortcut opens '$($link.TargetPath)'" }
$icon = $link.IconLocation -replace ',-?\d+$'
if (-not (Test-Path $icon)) { throw "the shortcut's icon '$icon' is not there" }

Start-Process $shortcut
$end = (Get-Date).AddSeconds(60)
do {
    Start-Sleep -Milliseconds 500
    $window = Get-Process paapeos-desktop -ErrorAction SilentlyContinue | Where-Object { $_.MainWindowHandle -ne 0 }
} until ($window -or (Get-Date) -gt $end)
if (-not $window) { throw 'no window opened from the shortcut' }
"the window '$($window.MainWindowTitle)' of $($window.Path)"
if ($window.Path -ne $exe) { throw "the shortcut started $($window.Path)" }
Stop-Process -Id $window.Id -Force
$window.WaitForExit()

Invoke-Msi '/x'
foreach ($left in $dir, $shortcut, $icon, 'HKCU:\Software\paapeOS\Desktop') {
    if (Test-Path $left) { throw "$left is left" }
}
if (Get-Listed) { throw 'the package is still among the installed applications' }
'installed, started and removed; nothing is left'
