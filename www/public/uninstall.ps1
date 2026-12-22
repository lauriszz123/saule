# Saule uninstaller for Windows: undoes what install.ps1 did.
#
#   irm https://lauriszz123.github.io/saule/uninstall.ps1 | iex
#
# Removes Saule's files from SAULE_HOME and Saule's entry from the user
# Path. Run twice, the second run finds nothing to remove and says so.
#
# Only what Saule writes is removed. Anything else in SAULE_HOME stays, and
# so does SAULE_HOME then. A folder that holds no saule.exe is not a Saule
# home, and nothing in it is touched, so a mistyped SAULE_HOME cannot empty
# another folder.
#
# Installed packages (packages\, native_packages\) are removed only when
# confirmed, or with SAULE_UNINSTALL_YES. Without a console to ask on, they
# stay.
#
# As with install.ps1, `iex` leaves no `param()` block, so every knob is an
# environment variable:
#
#   $env:SAULE_HOME              the install root, as given to install.ps1.
#                                Defaults to %USERPROFILE%\.saule.
#   $env:SAULE_UNINSTALL_YES=1   remove installed packages without asking.
#   $env:SAULE_KEEP_PACKAGES=1   keep installed packages without asking.
#                                Wins over SAULE_UNINSTALL_YES.
#   $env:SAULE_UNINSTALL_WAIT_PID
#                                wait for this process to end first.
#                                `saule uninstall` sets it to its own id,
#                                as Windows cannot delete a running .exe.

$ErrorActionPreference = 'Stop'

function Say  { param($m) Write-Host "saule: $m" }
function Fail { param($m) Write-Host "saule: error: $m" -ForegroundColor Red; exit 1 }

$sauleHome = if ($env:SAULE_HOME) { $env:SAULE_HOME } else { Join-Path $env:USERPROFILE '.saule' }
$sauleHome = $sauleHome.TrimEnd('\', '/')
$bin = Join-Path $sauleHome 'bin'
$script:removed = 0

# Saule's own names in SAULE_HOME. bin\ goes last: saule.exe is what marks
# the folder as a Saule home, so an interrupted run can be run again.
$toolchainFiles = @('channel', 'staged', 'repl_history', 'update-notice.lock', 'env')
$toolchainDirs  = @('tmp')
$binFiles = @(
    'saule.exe', 'saule-lsp.exe', 'saule.exe.old', 'saule-lsp.exe.old',
    '.saule.exe.new', '.saule-lsp.exe.new'
)
# What installed packages are made of: the trees, the libraries, their
# descriptions, and the receipts `saule list` reads.
$packageDirs = @('packages', 'native_packages', 'native_manifests', 'installed')

function Remove-Entry {
    param($path)
    if (Test-Path -LiteralPath $path) {
        Remove-Item -LiteralPath $path -Recurse -Force
        $script:removed++
    }
}

function Test-InUse {
    param($path)
    if (-not (Test-Path -LiteralPath $path)) { return $false }
    try {
        $stream = [IO.File]::Open($path, 'Open', 'ReadWrite', 'None')
        $stream.Close()
        return $false
    } catch {
        return $true
    }
}

# ─── Installed packages ─────────────────────────────────────────────────────
function Test-RemovePackages {
    if ($env:SAULE_KEEP_PACKAGES -eq '1') { return $false }
    if ($env:SAULE_UNINSTALL_YES -eq '1') { return $true }
    $any = $false
    foreach ($d in 'packages', 'native_packages') {
        $dir = Join-Path $sauleHome $d
        if ((Test-Path -LiteralPath $dir) -and (Get-ChildItem -LiteralPath $dir -Force | Select-Object -First 1)) {
            $any = $true
        }
    }
    # Nothing installed: nothing to keep.
    if (-not $any) { return $true }
    if (-not [Environment]::UserInteractive -or [Console]::IsInputRedirected) {
        Say 'keeping installed packages: there is no console to ask on, and SAULE_UNINSTALL_YES was not given'
        Say "they stay in $sauleHome; deleting that folder removes them"
        return $false
    }
    $answer = Read-Host "saule: remove the packages installed in $sauleHome too? [y/N]"
    return $answer -in @('y', 'Y', 'yes', 'Yes', 'YES')
}

# ─── SAULE_HOME ─────────────────────────────────────────────────────────────
function Remove-Home {
    if (-not $sauleHome -or $sauleHome -eq $env:USERPROFILE.TrimEnd('\') -or $sauleHome -match '^[A-Za-z]:$') {
        Fail "SAULE_HOME is '$sauleHome', which is not a Saule home. Nothing was removed."
    }
    if (-not (Test-Path -LiteralPath $sauleHome)) { return }
    if (-not ((Test-Path (Join-Path $bin 'saule.exe')) -or (Test-Path (Join-Path $bin 'saule-lsp.exe')))) {
        Say "$sauleHome has no saule.exe in bin\, so it is left alone"
        return
    }

    foreach ($exe in 'saule.exe', 'saule-lsp.exe') {
        if (Test-InUse (Join-Path $bin $exe)) {
            Fail "$(Join-Path $bin $exe) is in use. Close any running saule, and any editor running saule-lsp, then try again. Nothing was removed."
        }
    }

    $keptPackages = $false
    if (Test-RemovePackages) {
        foreach ($d in $packageDirs) { Remove-Entry (Join-Path $sauleHome $d) }
    } else {
        $keptPackages = $true
    }
    foreach ($f in $toolchainFiles) { Remove-Entry (Join-Path $sauleHome $f) }
    Get-ChildItem -LiteralPath $sauleHome -Filter 'update-notice-*.json' -Force |
        ForEach-Object { Remove-Entry $_.FullName }
    foreach ($d in $toolchainDirs) { Remove-Entry (Join-Path $sauleHome $d) }
    foreach ($f in $binFiles) { Remove-Entry (Join-Path $bin $f) }
    if ((Test-Path -LiteralPath $bin) -and -not (Get-ChildItem -LiteralPath $bin -Force)) {
        Remove-Item -LiteralPath $bin -Force
    }

    if (-not (Get-ChildItem -LiteralPath $sauleHome -Force)) {
        Remove-Item -LiteralPath $sauleHome -Force
        Say "removed $sauleHome"
    } elseif ($keptPackages) {
        Say "removed Saule from $sauleHome, keeping the installed packages"
    } else {
        Say "removed Saule from $sauleHome; what else is in it was left there"
    }
}

# ─── PATH ───────────────────────────────────────────────────────────────────
# The *user* Path, read from and written back to the registry, as
# install.ps1 does: $env:Path is the user and machine values joined, and
# writing that back would copy every system entry into the user's own.
function Remove-FromPath {
    $userPath = [Environment]::GetEnvironmentVariable('Path', 'User')
    if (-not $userPath) { return }
    $entries = $userPath -split ';'
    $kept = @($entries | Where-Object { $_.TrimEnd('\') -ne $bin })
    if ($kept.Count -eq $entries.Count) { return }
    [Environment]::SetEnvironmentVariable('Path', ($kept -join ';'), 'User')
    $script:removed++
    Say "removed $bin from the user Path"
}

if ($env:SAULE_UNINSTALL_WAIT_PID) {
    try { Wait-Process -Id ([int]$env:SAULE_UNINSTALL_WAIT_PID) -Timeout 30 } catch {}
    # The copy `saule uninstall` wrote, which nothing else will remove.
    if ($PSCommandPath) { Remove-Item -LiteralPath $PSCommandPath -Force -ErrorAction SilentlyContinue }
}

Remove-Home
Remove-FromPath

if ($script:removed -eq 0) {
    Say "nothing to remove: Saule is not installed in $sauleHome"
} else {
    Write-Host ''
    Say 'Saule is uninstalled. Open a new terminal for Path to forget it.'
    Say 'Editor plugins are separate; remove them in the editor:'
    Write-Host '  VS Code:   the Extensions view, Saule, Uninstall'
    Write-Host '  JetBrains: Settings, Plugins, Installed, Saule, Uninstall'
    Write-Host "  Neovim:    remove saule-nvim from the plugin manager's list"
    Write-Host ''
}
