[CmdletBinding()]
param(
    [switch]$BuildInstaller
)

$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
Push-Location $root
try {
    Write-Host "==> 1/5 Schema & release script checks" -ForegroundColor Cyan
    node scripts/check-schema.mjs
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
    node --test scripts/release.test.mjs
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

    Write-Host "==> 2/5 Rust fmt" -ForegroundColor Cyan
    cargo fmt --all -- --check
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

    Write-Host "==> 3/5 Rust clippy" -ForegroundColor Cyan
    cargo clippy --workspace --all-targets -- -D warnings
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

    Write-Host "==> 4/5 Rust unit & integration tests" -ForegroundColor Cyan
    cargo test --workspace
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

    Write-Host "==> 5/5 Desktop GUI tests & build" -ForegroundColor Cyan
    npm test --prefix apps/desktop
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
    npm run build --prefix apps/desktop
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

    if ($BuildInstaller) {
        Write-Host "==> Extra: Windows NSIS installer build" -ForegroundColor Cyan
        Push-Location apps/desktop
        try {
            npm run build:installer
            if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
        } finally {
            Pop-Location
        }
    }
    Write-Host "All checks passed." -ForegroundColor Green
} finally {
    Pop-Location
}
