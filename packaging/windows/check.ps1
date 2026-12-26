<#
.SYNOPSIS
Uses dist\Pond.exe as a user does: opens it, opens it again, and closes its window. Leaves a picture
of the screen in shots\windows. Meant for CI, because it takes the focus.

.PARAMETER Cli
pond-cli.exe, to see that a firewall in the way is noticed. That needs an administrator, and makes a
rule for this program that is taken away again.
#>
param([string]$Cli)

$ErrorActionPreference = 'Stop'
$root = (Resolve-Path (Join-Path $PSScriptRoot '..\..')).Path
$exe = Join-Path $root 'dist\Pond.exe'
$shots = Join-Path $root 'shots\windows'
New-Item -ItemType Directory -Force $shots | Out-Null
$place = Join-Path ([IO.Path]::GetTempPath()) "pond-check-$([guid]::NewGuid())"
New-Item -ItemType Directory "$place\received" | Out-Null
$env:POND_HOME = "$place\home"
$env:POND_FOLDER = "$place\received"
$env:POND_NAME = 'Checking'

function Save-Screen([string]$name) {
    Add-Type -AssemblyName System.Windows.Forms, System.Drawing
    $screen = [Windows.Forms.Screen]::PrimaryScreen.Bounds
    $picture = New-Object Drawing.Bitmap $screen.Width, $screen.Height
    $graphics = [Drawing.Graphics]::FromImage($picture)
    $graphics.CopyFromScreen($screen.Location, [Drawing.Point]::Empty, $screen.Size)
    $picture.Save((Join-Path $shots "$name.png"))
}

$pond = Start-Process $exe -PassThru
try {
    # Holds on to it, or its exit code can't be read later.
    $null = $pond.Handle
    for ($i = 0; $pond.MainWindowHandle -eq 0 -and $i -lt 60; $i++) {
        Start-Sleep -Milliseconds 500
        $pond.Refresh()
        if ($pond.HasExited) { throw "Pond ended by itself with $($pond.ExitCode)" }
    }
    if ($pond.MainWindowTitle -ne 'Pond') { throw "the window is called '$($pond.MainWindowTitle)'" }
    Start-Sleep 4
    Save-Screen 'open'

    $again = Start-Process $exe -PassThru
    $null = $again.Handle
    if (-not $again.WaitForExit(15000)) {
        Save-Screen 'twice'
        $again.Kill()
        throw 'a second Pond stayed open beside the first'
    }
    if ($again.ExitCode -ne 0) { throw "the second Pond ended with $($again.ExitCode)" }
    Write-Host 'ok: opened twice, there is one'

    if (-not $pond.CloseMainWindow()) { throw 'the window takes no wish to close' }
    if (-not $pond.WaitForExit(15000)) { throw 'Pond goes on after its window was closed' }
    if ($pond.ExitCode -ne 0) { throw "Pond ended with $($pond.ExitCode)" }
    Write-Host 'ok: closing the window ends Pond'
} finally {
    if (-not $pond.HasExited) { $pond.Kill() }
    Start-Sleep 1
    Remove-Item -Recurse -Force $place -ErrorAction SilentlyContinue
}

if (-not $Cli) { return }

$Cli = (Resolve-Path $Cli).Path
$rule = 'Pond check'
$home2 = Join-Path ([IO.Path]::GetTempPath()) "pond-check-$([guid]::NewGuid())"
Get-NetFirewallProfile | Format-Table Name, Enabled, DefaultInboundAction | Out-String | Write-Host
# Windows makes a rule of its own when a program listens for the first time.
function Clear-Rules {
    Get-NetFirewallApplicationFilter -Program $Cli -ErrorAction SilentlyContinue |
        Get-NetFirewallRule | Remove-NetFirewallRule
}
function Test-Walled {
    $told = & $Cli --home $home2 --name Checking --seconds 6 2>&1 | Out-String
    Write-Host $told
    $told -match 'Walled|walled'
}
try {
    Clear-Rules
    New-NetFirewallRule -DisplayName $rule -Program $Cli -Direction Inbound -Action Block | Out-Null
    if (-not (Test-Walled)) { throw 'a firewall that blocks Pond went unnoticed' }
    Clear-Rules
    New-NetFirewallRule -DisplayName $rule -Program $Cli -Direction Inbound -Action Allow | Out-Null
    if (Test-Walled) { throw 'Pond says the firewall is in the way, but it lets Pond through' }
    Write-Host 'ok: Pond knows whether the firewall lets it through'
} finally {
    Clear-Rules
    Remove-Item -Recurse -Force $home2 -ErrorAction SilentlyContinue
}
$global:LASTEXITCODE = 0
