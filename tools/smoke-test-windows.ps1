# End-to-end check of a built RustSuite on Windows, as the Windows app workflow
# runs it: the app starts with a new project and its proxy carries HTTP and
# HTTPS.
#
# The target runs on Python 3. Usage:
#   powershell -ExecutionPolicy Bypass -File tools\smoke-test-windows.ps1 [path\to\RustSuite]
param([string]$App = (Join-Path (Split-Path -Parent $PSScriptRoot) 'build\windows\RustSuite'))
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
$App = (Resolve-Path $App).Path
$Work = Join-Path ([IO.Path]::GetTempPath()) ("rustsuite-smoke-" + [Guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Force $Work | Out-Null
$target = $null

function Ok($what) { Write-Host "ok   $what" }
# Everything running from the app's folder.
function Ours { Get-CimInstance Win32_Process | Where-Object { $_.ExecutablePath -and $_.ExecutablePath.StartsWith($App, [StringComparison]::OrdinalIgnoreCase) } }
function Cleanup {
    Ours | ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }
    if ($target -and -not $target.HasExited) { Stop-Process -Id $target.Id -Force -ErrorAction SilentlyContinue }
    Start-Sleep -Seconds 1
    Remove-Item -Recurse -Force $Work -ErrorAction SilentlyContinue
}
function Fail($what) {
    Write-Host "FAIL: $what"
    if (Test-Path "$Work\app.log") { Write-Host "--- the app's own output"; Get-Content "$Work\app.log" -ErrorAction SilentlyContinue }
    Write-Host "--- listening ports"; netstat -ano | Select-String LISTENING | Out-Host
    Cleanup
    exit 1
}
function Code([string[]]$a) { $c = & curl.exe -s -o NUL -w '%{http_code}' @a 2>$null; if ($c) { $c } else { '000' } }
function Listening { try { ([Net.Sockets.TcpClient]::new('127.0.0.1', 8080)).Close(); $true } catch { $false } }

if (-not (Test-Path "$App\RustSuite.exe")) { Write-Host "FAIL: no app at $App"; exit 1 }

# A small local target: Python's file server, listing an empty folder.
New-Item -ItemType Directory -Force "$Work\site" | Out-Null
$target = Start-Process -PassThru -WindowStyle Hidden python -ArgumentList '-m', 'http.server', '8765', '--bind', '127.0.0.1', '--directory', "`"$Work\site`""
$up = $false
foreach ($i in 1..60) { if ((Code @('http://127.0.0.1:8765/')) -eq '200') { $up = $true; break }; Start-Sleep -Seconds 1 }
if (-not $up) { Fail 'the test target did not start' }

# A project on the command line skips the startup dialog. The proxy listener
# starts with the window, so wait until it takes connections.
Start-Process "$App\RustSuite.exe" -ArgumentList "`"$Work\smoke.rsuite`"" -RedirectStandardOutput "$Work\app.log" -RedirectStandardError "$Work\app.err"
$up = $false
foreach ($i in 1..180) { if (Listening) { $up = $true; break }; Start-Sleep -Seconds 1 }
if (-not $up) { Fail 'the proxy listener did not open on 127.0.0.1:8080' }
Ok 'app started, proxy listening'

$via = Code @('-x', 'http://127.0.0.1:8080', 'http://127.0.0.1:8765/')
if ($via -ne '200') { Fail "HTTP through the proxy (answer: $via)" }
Ok 'HTTP through the proxy'

& curl.exe -fs -x http://127.0.0.1:8080 http://rustsuite/cert/der -o "$Work\ca.der"
& certutil.exe -encode "$Work\ca.der" "$Work\ca.pem" | Out-Null
# Windows' own curl looks up revocation for every certificate; the proxy's are local, with nowhere to ask.
if ((Code @('--ssl-no-revoke', '--cacert', "$Work\ca.pem", '-x', 'http://127.0.0.1:8080', 'https://example.com/')) -ne '200') { Fail 'HTTPS through the proxy, trusting its CA' }
Ok 'HTTPS through the proxy, trusting its CA'
Cleanup
Write-Host 'smoke test passed'
