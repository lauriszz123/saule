# Saule installer for Windows.
#
#   irm https://lauriszz123.github.io/saule/install.ps1 | iex
#
# Downloads the release archive from the Saule project's GitHub releases,
# verifies it against SHA256SUMS, and installs both binaries into
# %USERPROFILE%\.saule\bin.
#
# Because `iex` runs this as an expression rather than as a script file, there
# is no `param()` block and no `$args` — every knob is an environment variable:
#
#   $env:SAULE_CHANNEL           `stable` (default) or `latest`.
#   $env:SAULE_VERSION           install this exact version instead of
#                                resolving a channel. Overrides SAULE_CHANNEL.
#   $env:SAULE_HOME              install root. Used verbatim — it *is* the
#                                directory, not a parent to append `.saule` to.
#   $env:SAULE_NO_MODIFY_PATH=1  install, but leave the user PATH alone.
#   $env:SAULE_RESOLVE_ONLY=1    print the version this would install and
#                                stop, downloading nothing. `saule upgrade`
#                                uses it.

$ErrorActionPreference = 'Stop'

# Windows PowerShell 5.1 still negotiates TLS 1.0 by default, which github.com
# refuses. PowerShell 7 ignores this because it already defaults higher.
try {
    [Net.ServicePointManager]::SecurityProtocol =
        [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12
} catch {}

# The one line to change if the project ever moves namespace. Release assets
# are served from the web host; the API is only consulted to find out which
# release is the latest one.
$GitHubHost = 'https://github.com'
$GitHubRepo = 'lauriszz123/saule'

$Web = "$GitHubHost/$GitHubRepo"
$Api = "https://api.github.com/repos/$GitHubRepo"

function Say  { param($m) Write-Host "saule: $m" }
function Fail { param($m) Write-Host "saule: error: $m" -ForegroundColor Red; exit 1 }

# ─── Which build does this machine need? ────────────────────────────────────
$arch = $env:PROCESSOR_ARCHITECTURE
if (-not $arch) { $arch = 'AMD64' }
switch ($arch) {
    'AMD64' { $triple = 'x86_64-pc-windows-msvc' }
    'ARM64' {
        # No native ARM64 build is published yet. Windows on ARM emulates x64
        # transparently, so the x64 archive genuinely works — it is just slower
        # than a native build would be. Say so rather than failing.
        Say 'no native ARM64 build yet; installing the x64 build, which runs under emulation'
        $triple = 'x86_64-pc-windows-msvc'
    }
    default { Fail "unsupported architecture '$arch'. Build from source: $Web" }
}

$sauleHome = if ($env:SAULE_HOME) { $env:SAULE_HOME } else { Join-Path $env:USERPROFILE '.saule' }

# ─── Which channel? ─────────────────────────────────────────────────────────
# Two channels, and the difference is a flag on the GitHub release rather than
# anything in the version number:
#
#   stable  the newest release that is *not* marked as a pre-release. Every
#           build is published as a pre-release and stays one until it is
#           blessed, so this channel moves only when somebody decides it
#           should. It is the default.
#   latest  the newest release of any kind — what `main` has just built.
#
# A version is `26.7` on both channels; stability is a property of the
# release, not of the version. The channel is remembered in
# `$SAULE_HOME\channel`, so re-running this script upgrades within the
# chosen channel instead of silently moving to the other one.
$channelFile = Join-Path $sauleHome 'channel'
$channel = if ($env:SAULE_CHANNEL) {
    $env:SAULE_CHANNEL
} elseif (Test-Path $channelFile) {
    $remembered = (Get-Content -Raw $channelFile).Trim()
    if ($remembered -in @('stable', 'latest')) { $remembered } else { 'stable' }
} else {
    'stable'
}
if ($channel -notin @('stable', 'latest')) {
    Fail "unknown channel '$channel'. Use 'stable' or 'latest', or set `$env:SAULE_VERSION."
}

# ─── Which version? ─────────────────────────────────────────────────────────
# Releases are tagged `v26.7`; the archives inside them carry the bare `26.7`.
# Both spellings are needed below.
if ($env:SAULE_VERSION) {
    $version = $env:SAULE_VERSION -replace '^v', ''
    $tag     = "v$version"
} else {
    # Invoke-RestMethod parses the JSON, so unlike install.sh there is no
    # hand-rolled parsing to get wrong.
    #
    # These calls cost an API request. Anonymous callers get 60 an hour per
    # IP, so a large office that shares one address can run the limit down
    # between them; setting $env:SAULE_VERSION skips the call entirely.
    #
    # `/releases/latest` excludes pre-releases, which is the whole mechanism
    # behind the stable channel. `/releases?per_page=1` includes them, which
    # is what makes it the right endpoint for `latest`.
    $endpoint = if ($channel -eq 'stable') { "$Api/releases/latest" } else { "$Api/releases?per_page=1" }
    try {
        $response = Invoke-RestMethod -UseBasicParsing $endpoint
    } catch {
        if ($channel -eq 'stable') {
            Fail "could not resolve the latest stable release from $Web/releases.`n    Are you online, and has any release been marked stable yet?`n    Try `$env:SAULE_CHANNEL='latest', or set `$env:SAULE_VERSION to install a specific one."
        } else {
            Fail "could not resolve the newest release from $Web/releases.`n    Are you online, and does the project have a published release yet?`n    Set `$env:SAULE_VERSION to install a specific one."
        }
    }
    # The list endpoint answers with an array; `/releases/latest` with one object.
    $release = if ($response -is [array]) { $response[0] } else { $response }
    $tag     = $release.tag_name
    $version = $tag -replace '^v', ''
    if (-not $version) { Fail "could not read a version from the $channel release. Set `$env:SAULE_VERSION to install a specific one." }
}

# `saule upgrade` asks which version this would install before deciding
# whether to install it, so the one copy of the channel rules is this one.
if ($env:SAULE_RESOLVE_ONLY -eq '1') {
    Write-Output $version
    exit 0
}

$archive   = "saule-$version-$triple.zip"
$base      = "$Web/releases/download/$tag"

# Naming the channel matters when a bug report says "I installed the latest":
# on the stable channel that is a different build from the one `main` built
# today, and the two are told apart only here.
if ($env:SAULE_VERSION) {
    Say "installing Saule $version for $triple (pinned)"
} else {
    Say "installing Saule $version for $triple ($channel channel)"
}

$tmp = Join-Path ([IO.Path]::GetTempPath()) ("saule-install-" + [Guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Force -Path $tmp | Out-Null
try {
    Say "downloading $archive"
    try {
        Invoke-WebRequest -UseBasicParsing "$base/$archive" -OutFile (Join-Path $tmp $archive)
    } catch {
        Fail "could not download $archive.`n    Is $version a published release? See $Web/releases"
    }
    try {
        Invoke-WebRequest -UseBasicParsing "$base/SHA256SUMS" -OutFile (Join-Path $tmp 'SHA256SUMS')
    } catch {
        Fail 'could not download SHA256SUMS — refusing to install unverified binaries'
    }

    # ─── Verify ─────────────────────────────────────────────────────────────
    # Never skipped: `irm | iex` installing an unverified binary is the single
    # riskiest thing this script could do.
    #
    # SHA256SUMS is written by `sha256sum` on Linux, so it lists every
    # platform's archive as "<hash>  <name>". Only our own line matters.
    $line = Get-Content (Join-Path $tmp 'SHA256SUMS') |
        Where-Object { $_ -match "\s\*?$([regex]::Escape($archive))\s*$" } |
        Select-Object -First 1
    if (-not $line) { Fail "$archive is not listed in SHA256SUMS — refusing to install" }

    $expected = ($line -split '\s+')[0]
    $actual   = (Get-FileHash -Algorithm SHA256 -Path (Join-Path $tmp $archive)).Hash
    if ($actual -ne $expected.ToUpperInvariant() -and $actual -ne $expected) {
        Fail "checksum mismatch for $archive — refusing to install`n    expected $expected`n    got      $actual"
    }
    Say 'checksum ok'

    # ─── Install ────────────────────────────────────────────────────────────
    Expand-Archive -Path (Join-Path $tmp $archive) -DestinationPath $tmp -Force
    $unpacked = Join-Path $tmp "saule-$version-$triple"
    if (-not (Test-Path $unpacked)) { Fail "$archive did not contain saule-$version-$triple" }

    # The directories the toolchain expects to exist. `native_packages` is what
    # dynamic_packages/discovery.rs reads: each package is one library there,
    # carrying its own description.
    foreach ($d in 'bin', 'native_packages', 'tmp') {
        New-Item -ItemType Directory -Force -Path (Join-Path $sauleHome $d) | Out-Null
    }

    $bin = Join-Path $sauleHome 'bin'
    # A running saule.exe cannot be overwritten, which is the normal way a
    # re-install fails on Windows and produces a thoroughly unhelpful error.
    foreach ($exe in 'saule.exe', 'saule-lsp.exe') {
        $dest = Join-Path $bin $exe
        if (Test-Path $dest) {
            try { Move-Item $dest "$dest.old" -Force; Remove-Item "$dest.old" -Force -EA SilentlyContinue }
            catch { Fail "$dest is in use. Close any running saule or editor language server and try again." }
        }
        Copy-Item (Join-Path $unpacked $exe) $dest -Force
    }
    # Remembered so the next run of this script stays on the same channel. An
    # explicit SAULE_VERSION does not change it: pinning one build is not a
    # decision to leave the current channel.
    if (-not $env:SAULE_VERSION) {
        try { Set-Content -Path $channelFile -Value $channel -NoNewline } catch {}
    }

    Say "installed to $bin"

    # Both binaries matter. `saule-lsp` is the language server every editor
    # plugin uses; without it on PATH there is syntax highlighting and
    # indentation but no diagnostics, hover or formatting.
    $got = & (Join-Path $bin 'saule.exe') --version
    if ($got -ne "saule $version") { Fail "installed binary reports '$got', expected 'saule $version'" }

    # ─── PATH ───────────────────────────────────────────────────────────────
    if ($env:SAULE_NO_MODIFY_PATH -eq '1') {
        Say "leaving PATH alone as asked; add $bin to it yourself"
    } else {
        # The *user* PATH, read back from the registry rather than from
        # $env:PATH — the process copy is the user and machine values already
        # concatenated, and writing that back would duplicate every system
        # entry into the user's own PATH permanently.
        $userPath = [Environment]::GetEnvironmentVariable('Path', 'User')
        if (-not $userPath) { $userPath = '' }
        $entries = $userPath -split ';' | Where-Object { $_ -ne '' }
        if ($entries -contains $bin) {
            Say 'already on PATH'
        } else {
            [Environment]::SetEnvironmentVariable('Path', (@($bin) + $entries) -join ';', 'User')
            Say 'added to your user PATH'
        }
        # So the current session works without being restarted.
        $env:Path = "$bin;$env:Path"
    }

    Write-Host ''
    Say "$got is installed."
    Write-Host ''
    Write-Host '  Open a new terminal, then run:  saule --version'
    Write-Host ''
}
finally {
    Remove-Item -Recurse -Force $tmp -ErrorAction SilentlyContinue
}
