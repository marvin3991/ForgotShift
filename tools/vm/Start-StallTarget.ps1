<#
.SYNOPSIS
在虛擬機的桌面上開一個「出現中文字時會停頓」的測試視窗，用來測對方的程式沒有回應時 ForgotShift 怎麼處理。

.DESCRIPTION
記事本的停頓長短每次不同，也不是每次都有。這支腳本開的視窗（guest\Show-StallTarget.ps1）
在文字方塊第一次出現中文字時固定停頓 StallMs 毫秒，可以重複測同一種情況。

做的事：關掉先前開的測試視窗、把 guest 腳本寫進虛擬機、啟動、等一下之後擷取畫面。
視窗啟動後不會在最上層，也沒有焦點：照擷取的畫面找到文字方塊裡的一點，交給 Invoke-ImeTrace.ps1 去點。

.EXAMPLE
pwsh -NoProfile -File tools\vm\Start-StallTarget.ps1 -StallMs 600
pwsh -NoProfile -File tools\vm\Invoke-ImeTrace.ps1 -Name stall-600 -Mode Convert -Plan read:1800:10 -ClickX 1600 -ClickY 600 -TraceLeadSeconds 12
#>
param(
    # 第一次出現中文字時停頓多久（毫秒）。
    [Parameter(Mandatory)][ValidateRange(0, 60000)][int]$StallMs,
    [string]$VMName = 'ForgotShiftTest',
    [string]$OutDir = 'D:\ForgotShift-VM\logs\cold-boot'
)
chcp 65001 > $null
[Console]::OutputEncoding = [System.Text.Encoding]::UTF8
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

# 啟動之後等多久再擷取畫面。
$SettleSeconds = 6
$ScreenWidth = 1920
$ScreenHeight = 1080
$GuestScript = 'C:\ForgotShift\Show-StallTarget.ps1'

Import-Module (Join-Path $PSScriptRoot 'VmInput.psm1') -Force
Import-Module (Join-Path $PSScriptRoot 'VmGuest.psm1') -Force
if (-not (Test-Path -LiteralPath $OutDir)) { New-Item -ItemType Directory -Path $OutDir | Out-Null }

$text = [System.IO.File]::ReadAllText((Join-Path $PSScriptRoot 'guest\Show-StallTarget.ps1')).TrimStart([char]0xFEFF)
$session = New-GuestSession -VMName $VMName
try {
    Invoke-Command -Session $session -ScriptBlock {
        param($path, $text)
        # 先前開的測試視窗是這支腳本自己啟動的 PowerShell，用命令列認出來再關掉。
        Get-CimInstance Win32_Process -Filter "Name = 'powershell.exe'" |
            Where-Object { $_.CommandLine -like '*Show-StallTarget.ps1*' } |
            ForEach-Object { Stop-Process -Id $_.ProcessId -Force }
        # Windows PowerShell 5.1 讀腳本要有 BOM。
        [System.IO.File]::WriteAllText($path, $text, (New-Object System.Text.UTF8Encoding($true)))
    } -ArgumentList $GuestScript, $text
    Start-GuestProgram -Session $session -Hidden -FilePath 'powershell.exe' -Arguments "-NoProfile -ExecutionPolicy Bypass -File $GuestScript -StallMs $StallMs"
} finally {
    Remove-PSSession $session
}
Start-Sleep -Seconds $SettleSeconds
$shot = Join-Path $OutDir "stall-target-$StallMs.png"
Save-VmScreenshot -VMName $VMName -Path $shot -Width $ScreenWidth -Height $ScreenHeight
"測試視窗已啟動（停頓 $StallMs 毫秒）。畫面：$shot"
