<#
.SYNOPSIS
  在本机启动两个互相隔离的 LanLink 实例，用来演示/测试配对、聊天、文件和远控。

.DESCRIPTION
  每台「设备」有自己的数据目录（默认 %TEMP%\lanlink-dev\A 和 ...\B）、设备名、
  TCP 监听端口和下载目录：
    A: 127.0.0.1:47821   B: 127.0.0.1:47831
  启动后在任一窗口的「手动连接」里输入 127.0.0.1:47821（或 47831）即可配对。
  同一台机器上只有一个实例能占用 UDP 47822 做自动发现，另一个会提示
  「局域网自动发现不可用」——用上面的手动地址即可。同一局域网的两台真机不受影响。

  需要先构建：cargo build -p lanlink-app
  重置演示数据：.\scripts\dev-two-instances.ps1 -Reset
#>
param(
    [string]$Exe = (Join-Path (Split-Path -Parent $PSScriptRoot) 'target\debug\lanlink.exe'),
    [switch]$Reset
)

$ErrorActionPreference = 'Stop'
if (-not (Test-Path -LiteralPath $Exe)) {
    throw "找不到 $Exe。请先运行 cargo build -p lanlink-app，或用 -Exe 指定 exe 路径。"
}
$exe = (Resolve-Path -LiteralPath $Exe).Path
$root = Join-Path ([System.IO.Path]::GetTempPath()) 'lanlink-dev'
if ($Reset -and (Test-Path -LiteralPath $root)) {
    Remove-Item -LiteralPath $root -Recurse -Force
}
New-Item -ItemType Directory -Force -Path $root | Out-Null

$profiles = @(
    @{ Key = 'A'; Name = '开发机 A'; Port = 47821 },
    @{ Key = 'B'; Name = '开发机 B'; Port = 47831 }
)
foreach ($profile in $profiles) {
    $dir = Join-Path $root $profile.Key
    New-Item -ItemType Directory -Force -Path $dir | Out-Null
    $settingsPath = Join-Path $dir 'settings.json'
    if (-not (Test-Path -LiteralPath $settingsPath)) {
        $json = @{
            name         = $profile.Name
            listen_port  = $profile.Port
            download_dir = (Join-Path $dir 'downloads')
        } | ConvertTo-Json
        # PowerShell 5.1 would add a BOM with Set-Content -Encoding UTF8.
        [System.IO.File]::WriteAllText($settingsPath, $json, (New-Object System.Text.UTF8Encoding($false)))
    }
}

$previous = $env:LANLINK_DATA_DIR
$previousMulti = $env:LANLINK_ALLOW_MULTI
try {
    # 仅 debug 构建识别的开发开关：允许两个本机 profile 同时运行，便于互相配对测试。
    $env:LANLINK_ALLOW_MULTI = '1'
    foreach ($profile in $profiles) {
        $env:LANLINK_DATA_DIR = Join-Path $root $profile.Key
        Start-Process -FilePath $exe -WorkingDirectory $root | Out-Null
        Write-Host "已启动 $($profile.Name)：端口 $($profile.Port)，数据目录 $env:LANLINK_DATA_DIR"
    }
}
finally {
    $env:LANLINK_DATA_DIR = $previous
    $env:LANLINK_ALLOW_MULTI = $previousMulti
}

Write-Host ''
Write-Host '在任一窗口的手动连接里输入 127.0.0.1:47821 或 127.0.0.1:47831 开始配对。'
Write-Host "数据目录：$root（用 -Reset 重置）"
