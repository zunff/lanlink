#Requires -RunAsAdministrator
<#
.SYNOPSIS
  允许 LanLink 在 Windows「专用网络」上接收入站连接。

.DESCRIPTION
  Windows 防火墙通常会在首次监听端口时弹出提示；如果当时点了「取消」或者
  收不到另一台设备的连接，可以用管理员 PowerShell 运行本脚本。
  规则只针对指定的 LanLink.exe、只对专用网络（家庭/工作 Wi-Fi）生效。
  卸载方式：Remove-NetFirewallRule -DisplayName 'LanLink (Private)'
#>
param(
    [string]$ExePath = (Join-Path (Split-Path -Parent $PSScriptRoot) 'target\release\lanlink.exe')
)

$ErrorActionPreference = 'Stop'
if (-not (Test-Path -LiteralPath $ExePath)) {
    throw "找不到 LanLink.exe：$ExePath。请先 cargo build --release -p lanlink-app，或用 -ExePath 指定实际路径。"
}
$exe = (Resolve-Path -LiteralPath $ExePath).Path
Get-NetFirewallRule -DisplayName 'LanLink (Private)' -ErrorAction SilentlyContinue |
    Remove-NetFirewallRule
New-NetFirewallRule -DisplayName 'LanLink (Private)' `
    -Direction Inbound -Program $exe -Action Allow -Profile Private `
    -Description 'LanLink LAN chat / file transfer / remote control (private networks only)' | Out-Null
Write-Host "已允许 $exe 在专用网络上接收入站连接（规则：LanLink (Private)）。"
Write-Host "如需撤销：Remove-NetFirewallRule -DisplayName 'LanLink (Private)'"

