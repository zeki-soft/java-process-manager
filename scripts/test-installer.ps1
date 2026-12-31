# ビルド済みのインストーラーを実際に実行し、上書き更新と削除を確かめる。
# 専用のフォルダと接続先を使い、最後に取り除く。既に入っているPCでは実行しない。
[CmdletBinding()]
param([Parameter(Mandatory)][string]$Installer)

$ErrorActionPreference = "Stop"
$name = "Java Process Manager"
$run = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Run"
$uninstall = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\$name"
if (-not (Test-Path $run)) { New-Item $run | Out-Null }
if ((Test-Path $uninstall) -or (Get-ItemProperty $run).$name) { throw "$name は既に入っているので、確認できません" }

$root = Join-Path ([IO.Path]::GetTempPath()) "jpm-installer-$([guid]::NewGuid().ToString('N'))"
$dir = "$root\app"
$env:JAVA_MANAGER_HOME = "$root\home"
$env:JAVA_MANAGER_PIPE = "\\.\pipe\jpm-installer-$PID"
$cli = "$dir\java-manager.exe"
$daemon = "$dir\java-managerd.exe"
$mcp = $null
$blocker = $null

function Assert($condition, $message) { if (-not $condition) { throw "失敗: $message" }; Write-Host "OK: $message" }
# 空白のあるパスでも、/D= は引用符なしで最後に書く決まり。
function Install { (Start-Process $Installer "/S /NS /D=$dir" -Wait -PassThru).ExitCode }
# _?= を付けると、別のフォルダへ写さずに実行するので、終わるまで待てる。
function Uninstall($options) { (Start-Process "$dir\uninstall.exe" "/S $options _?=$dir" -Wait -PassThru).ExitCode }
function Get-Hash($path) { (Get-FileHash $path).Hash }
# 末尾に足しても実行できるので、置き換わったかどうかの目印にする。
function Add-Mark($path) { $file = [IO.File]::Open($path, "Append"); $file.WriteByte(0); $file.Close() }

try {
    Assert ((Install) -eq 0) "新しく入れられる"
    $original = @{ $cli = Get-Hash $cli; $daemon = Get-Hash $daemon }

    foreach ($path in $cli, $daemon) { Add-Mark $path }
    & $cli daemon start --json | Out-Null
    $info = [Diagnostics.ProcessStartInfo]::new($cli, "mcp")
    $info.UseShellExecute = $false
    $info.RedirectStandardInput = $true
    $mcp = [Diagnostics.Process]::Start($info)
    Start-Sleep 1
    Assert (-not $mcp.HasExited) "MCPサーバーが動いている"
    Assert ((Install) -eq 0) "常駐プロセスとMCPサーバーが動いていても更新できる"
    foreach ($path in $cli, $daemon) { Assert ((Get-Hash $path) -eq $original[$path]) "$(Split-Path -Leaf $path) が新しくなる" }
    Assert (-not (& $cli daemon status --json | ConvertFrom-Json).running) "更新の前に常駐プロセスが止まる"
    Assert (-not $mcp.HasExited) "MCPサーバーは動き続ける"
    $mcp.Kill(); $mcp.WaitForExit()

    # 応答しない常駐プロセスの代わり。
    foreach ($path in $cli, $daemon) { Add-Mark $path }
    $marked = Get-Hash $daemon
    $blocker = [IO.Pipes.NamedPipeServerStream]::new("jpm-installer-$PID", "InOut", 1)
    Assert ((Install) -ne 0) "常駐プロセスを止められなければ更新しない"
    Assert ((Get-Hash $daemon) -eq $marked) "中断したら、元のファイルを変えない"
    $blocker.Dispose(); $blocker = $null

    New-ItemProperty $run -Name $name -Value "`"$dir\java-manager-desktop.exe`" --minimized" | Out-Null
    Assert ((Uninstall "/UPDATE") -eq 0) "更新のために旧版を消せる"
    Assert ((Get-ItemProperty $run).$name) "更新では、ログオン時の自動起動を残す"
    Assert ((Install) -eq 0) "消した後に入れ直せる"
    Assert (-not (Get-ChildItem $dir -Filter "*.old-*")) "退避したファイルが残らない"
    Assert ((Uninstall "") -eq 0) "削除できる"
    Assert (-not (Get-ItemProperty $run).$name) "削除では、ログオン時の自動起動も消す"
    Assert (-not (Test-Path $daemon)) "実行ファイルが残らない"
    Write-Host "Installer checks passed." -ForegroundColor Green
} finally {
    if ($blocker) { $blocker.Dispose() }
    if ($mcp -and -not $mcp.HasExited) { $mcp.Kill(); $mcp.WaitForExit() }
    if (Test-Path $cli) { & $cli daemon stop --json | Out-Null }
    if ((Test-Path $uninstall) -and (Test-Path "$dir\uninstall.exe")) { Uninstall "" | Out-Null }
    Remove-ItemProperty $run -Name $name -ErrorAction SilentlyContinue
    Remove-Item $root -Recurse -Force -ErrorAction SilentlyContinue
}
