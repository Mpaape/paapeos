# Installs the paapeOS agent as a Windows service, or removes it and
# everything it made. A paapeOS server serves this file at /install.ps1, with
# the block below filled in from a release whose signature it checked; the
# enrolment page gives the line that checks this file and runs it. What it
# does and why: docs/adr/0043-installers.md.
#
#   powershell -NoProfile -ExecutionPolicy Bypass -File install.ps1 -Url https://paapeos.example.org
#   powershell -NoProfile -ExecutionPolicy Bypass -File install.ps1 -Uninstall
#
# In a PowerShell run as administrator. The enrolment token comes from the
# environment (PAAPEOS_ENROLMENT_TOKEN), never from an argument. Everything
# after the download is done by paapeos-agent itself.
# A plain script, not an advanced one: what it does not know stays in $args
# and goes to paapeos-agent install (--label zone=attic, ...).
param(
    [string]$Url = '',
    [switch]$Uninstall,
    [switch]$DryRun
)
$Rest = @($args)
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
Set-StrictMode -Version 3

# --- release: written by the server ---
$ReleaseVersion = ''
$ReleaseSource = ''
$ReleaseSums = @()
# --- end of release ---

function Fail([string]$Message) {
    [Console]::Error.WriteLine("paapeos-install: $Message")
    exit 1
}
function Say([string]$Message) {
    [Console]::Error.WriteLine("paapeos-install: $Message")
}

if (-not $ReleaseVersion -or -not $ReleaseSource -or $ReleaseSums.Count -eq 0) {
    Fail 'this copy names no release: download it from a paapeOS server (its /install.ps1)'
}
$principal = New-Object Security.Principal.WindowsPrincipal([Security.Principal.WindowsIdentity]::GetCurrent())
if (-not $DryRun -and -not $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
    Fail 'run this in a PowerShell opened as administrator; nothing was changed'
}

# Windows on Arm runs the x86_64 agent through its emulation.
$machine = $env:PROCESSOR_ARCHITEW6432
if (-not $machine) { $machine = $env:PROCESSOR_ARCHITECTURE }
switch ($machine) {
    'AMD64' { $arch = 'x86_64' }
    'ARM64' { $arch = 'x86_64'; Say 'Windows on Arm: the x86_64 agent runs through emulation' }
    default { Fail "no paapeos-agent is built for $machine; nothing was changed" }
}
$name = "paapeos-agent-$ReleaseVersion-$arch-pc-windows-msvc"
$archive = "$name.zip"
$expected = $null
foreach ($line in $ReleaseSums) {
    $parts = $line -split '\s+', 2
    if ($parts.Count -eq 2 -and $parts[1] -eq $archive) { $expected = $parts[0].ToLowerInvariant() }
}
if (-not $expected) { Fail "release $ReleaseVersion has no $archive; nothing was changed" }

# Downloads only over HTTPS, unless the server was given a plain HTTP mirror.
$source = "$ReleaseSource/v$ReleaseVersion/$archive"
if (-not $ReleaseSource.StartsWith('https://') -and -not $ReleaseSource.StartsWith('http://')) {
    Fail "the release source $ReleaseSource is not an http or https address"
}
[Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12

# The archive is checked, unpacked and run where only administrators and
# the system may write. %TEMP% is the signed-in user's even in an elevated
# PowerShell, and a program of theirs could replace paapeos-agent.exe
# between the check and the run. Under Program Files nobody else can write
# from the start; the directory is then closed to all but Administrators
# and SYSTEM, inheritance cut, before anything is put in it. A dry run,
# which needs no administrator, uses %TEMP%: nothing runs elevated.
$under = $env:ProgramFiles
$elevated = $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
if ($DryRun -and -not $elevated) { $under = [IO.Path]::GetTempPath() }
$work = Join-Path $under ('paapeOS-install-' + [guid]::NewGuid().ToString('N'))
$code = 1
try {
    New-Item -ItemType Directory -Path $work | Out-Null
    if ($elevated) {
        # Its owner is already Administrators (an elevated token's default).
        $acl = New-Object Security.AccessControl.DirectorySecurity
        $acl.SetAccessRuleProtection($true, $false)
        foreach ($sid in 'S-1-5-32-544', 'S-1-5-18') {
            $who = New-Object Security.Principal.SecurityIdentifier $sid
            $acl.AddAccessRule((New-Object Security.AccessControl.FileSystemAccessRule(
                $who, 'FullControl', 'ContainerInherit,ObjectInherit', 'None', 'Allow')))
        }
        Set-Acl -Path $work -AclObject $acl
    }
    $file = Join-Path $work $archive
    Say "downloading $archive"
    try {
        Invoke-WebRequest -UseBasicParsing -Uri $source -OutFile $file
    } catch {
        Fail "could not download ${source}: $($_.Exception.Message); nothing was changed"
    }
    $actual = (Get-FileHash -Algorithm SHA256 -Path $file).Hash.ToLowerInvariant()
    if ($actual -ne $expected) {
        Fail "$archive does not match its checksum (expected $expected, got $actual); nothing was changed"
    }
    Say "$archive matches the checksum of the signed release"
    Expand-Archive -Path $file -DestinationPath $work
    $agent = Join-Path (Join-Path $work $name) 'paapeos-agent.exe'
    if (-not (Test-Path $agent)) { Fail "$archive holds no paapeos-agent.exe" }

    $arguments = @()
    if ($Uninstall) {
        $arguments += @('uninstall', '--purge')
    } else {
        $arguments += 'install'
        if ($Url) { $arguments += @('--url', $Url) }
    }
    if ($DryRun) { $arguments += '--dry-run' }
    if (-not $Uninstall) { $arguments += $Rest }
    # Windows PowerShell can turn what a program writes to stderr (the
    # agent's warnings) into errors that stop the script: the exit code
    # says how it went.
    $ErrorActionPreference = 'Continue'
    & $agent @arguments
    $code = $LASTEXITCODE
} finally {
    Remove-Item -Recurse -Force -Path $work -ErrorAction SilentlyContinue
}
exit $code
