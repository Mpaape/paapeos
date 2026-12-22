# What a person does with the desktop client's windows on Windows, through
# UI Automation: read, type, close, take a picture. For windows.sh.
param([Parameter(Mandatory)][string]$Do, [string]$What, [string]$To)
$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = New-Object System.Text.UTF8Encoding $false
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes, System.Windows.Forms, System.Drawing

if ($Do -eq 'png') {
    $image = [Drawing.Image]::FromFile($What)
    $image.Save($To, [Drawing.Imaging.ImageFormat]::Png)
    exit 0
}

$program = Get-Process paapeos-desktop -ErrorAction SilentlyContinue | Select-Object -First 1
if (-not $program) { exit 1 }
if ($Do -eq 'pid') { $program.Id; exit 0 }
if ($Do -eq 'stop') { Stop-Process -Id $program.Id -Force; exit 0 }

$scope = [Windows.Automation.TreeScope]
$element = [Windows.Automation.AutomationElement]
$mine = New-Object Windows.Automation.PropertyCondition $element::ProcessIdProperty, $program.Id
$windows = @($element::RootElement.FindAll($scope::Children, $mine) | Where-Object { $_.Current.Name })
if ($Do -eq 'titles') { $windows | ForEach-Object { $_.Current.Name }; exit 0 }
if (-not $windows) { exit 1 }
# The newest window is the first: the one in front.
$window = $windows[0]

switch ($Do) {
    'texts' {
        $all = [Windows.Automation.Condition]::TrueCondition
        $window.FindAll($scope::Descendants, $all) | ForEach-Object { $_.Current.Name } | Where-Object { $_ }
    }
    'shot' {
        $box = $window.Current.BoundingRectangle
        $area = New-Object Drawing.Rectangle ([int]$box.X), ([int]$box.Y), ([int]$box.Width), ([int]$box.Height)
        $area.Intersect([Windows.Forms.SystemInformation]::VirtualScreen)
        $image = New-Object Drawing.Bitmap $area.Width, $area.Height
        [Drawing.Graphics]::FromImage($image).CopyFromScreen($area.Location, [Drawing.Point]::Empty, $area.Size)
        $image.Save($What, [Drawing.Imaging.ImageFormat]::Bmp)
    }
    'search' {
        # The page in the window: the window itself takes no focus.
        $page = New-Object Windows.Automation.PropertyCondition $element::ControlTypeProperty, ([Windows.Automation.ControlType]::Document)
        $window.FindFirst($scope::Descendants, $page).SetFocus()
        foreach ($keys in '/', $What, '{ENTER}') {
            Start-Sleep -Seconds 1
            [Windows.Forms.SendKeys]::SendWait($keys)
        }
    }
    'close' {
        $window.GetCurrentPattern([Windows.Automation.WindowPattern]::Pattern).Close()
    }
    default { throw "unknown: $Do" }
}
