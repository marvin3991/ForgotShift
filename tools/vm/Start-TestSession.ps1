<#
.SYNOPSIS
讓測試用虛擬機進入可以開始測試的狀態：ForgotShift（正常模式）與觀察提示框的腳本都在桌面上執行。

.DESCRIPTION
做的事，依序：
1. 等虛擬機開機完成、測試帳號自動登入桌面。
2. 虛擬機裡的 ForgotShift.exe 和主機指定的那一份不同時，複製過去（它在執行中就先停下）。
3. 沒有設定檔時寫入一份預設的（已做過首次執行），不覆蓋既有的。
4. 把觀察提示框的腳本寫進虛擬機，啟動 ForgotShift 與這支腳本。上一次的提示框記錄會改名留著。

ForgotShift 用正常模式啟動，沒有加 --accept-simulated-keys：
按鍵是從主機經由 Hyper-V 的虛擬鍵盤送進來的，不是模擬按鍵。

.EXAMPLE
pwsh -NoProfile -File tools\vm\Start-TestSession.ps1
#>
param(
    [string]$VMName = 'ForgotShiftTest',
    [string]$ExePath = '',
    [int]$TimeoutSeconds = 600
)
chcp 65001 > $null
[Console]::OutputEncoding = [System.Text.Encoding]::UTF8
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

$PollSeconds = 5
# 虛擬機裡的位置。
$GuestRoot = 'C:\ForgotShift'
$GuestExe = "$GuestRoot\ForgotShift.exe"
$GuestData = "$GuestRoot\data"
$GuestWork = "$GuestRoot\work"
# 沒有設定檔時寫入的預設值：已做過首次執行，其餘和程式的預設相同。
$DefaultSettings = @'
{
  "version": 1,
  "first_run_done": true,
  "block_enter_apps": [
    "LINE.exe",
    "chrome.exe",
    "msedge.exe"
  ],
  "disabled_apps": [],
  "use_manual_phrases": true,
  "use_learned_phrases": true,
  "exported_phrases_path": null,
  "undo_hotkey": "Ctrl+Alt+U"
}
'@

$repo = Split-Path -Parent (Split-Path -Parent $PSScriptRoot)
if (-not $ExePath) { $ExePath = Join-Path $repo 'target\release\ForgotShift.exe' }
if (-not (Test-Path -LiteralPath $ExePath)) { throw "找不到 ForgotShift.exe：$ExePath" }

Import-Module (Join-Path $PSScriptRoot 'VmGuest.psm1') -Force
$credential = Get-GuestCredential

if ((Get-VM -Name $VMName).State -ne 'Running') { throw "虛擬機 $VMName 沒有在執行。先 Start-VM。" }

# ---- 1. 等桌面 ----
$deadline = (Get-Date).AddSeconds($TimeoutSeconds)
$session = $null
while (-not $session) {
    if ((Get-Date) -gt $deadline) { throw "等了 $TimeoutSeconds 秒，虛擬機的桌面還沒準備好。" }
    try {
        $candidate = New-PSSession -VMName $VMName -Credential $credential -ErrorAction Stop
        $ready = Invoke-Command -Session $candidate -ScriptBlock {
            [bool](Get-CimInstance Win32_ComputerSystem).UserName -and [bool](Get-Process explorer -ErrorAction SilentlyContinue)
        }
        if ($ready) { $session = $candidate } else { Remove-PSSession $candidate }
    } catch {
        # 還在開機。
    }
    if (-not $session) { Start-Sleep -Seconds $PollSeconds }
}
'虛擬機的桌面準備好了'

try {
    # ---- 2. ForgotShift.exe ----
    $hostHash = (Get-FileHash -LiteralPath $ExePath -Algorithm SHA256).Hash
    $guestHash = Invoke-Command -Session $session -ScriptBlock {
        param($root, $data, $work, $exe)
        foreach ($dir in $root, $data, $work) {
            if (-not (Test-Path -LiteralPath $dir)) { New-Item -ItemType Directory -Path $dir | Out-Null }
        }
        if (Test-Path -LiteralPath $exe) { (Get-FileHash -LiteralPath $exe -Algorithm SHA256).Hash } else { '' }
    } -ArgumentList $GuestRoot, $GuestData, $GuestWork, $GuestExe
    if ($guestHash -ne $hostHash) {
        Invoke-Command -Session $session -ScriptBlock { Get-Process ForgotShift -ErrorAction SilentlyContinue | Stop-Process -Force }
        Copy-Item -ToSession $session -Path $ExePath -Destination $GuestExe -Force
        "已複製 ForgotShift.exe（SHA-256 開頭 $($hostHash.Substring(0, 12))）"
    } else {
        "虛擬機裡的 ForgotShift.exe 和主機的相同（SHA-256 開頭 $($hostHash.Substring(0, 12))）"
    }

    # ---- 3、4. 設定檔、觀察腳本、啟動 ----
    $watcher = [System.IO.File]::ReadAllText((Join-Path $PSScriptRoot 'guest\Watch-Overlay.ps1')).TrimStart([char]0xFEFF)
    Invoke-Command -Session $session -ScriptBlock {
        param($root, $data, $work, $settings, $watcher)
        $settingsPath = "$data\settings.json"
        if (-not (Test-Path -LiteralPath $settingsPath)) {
            [System.IO.File]::WriteAllText($settingsPath, $settings, (New-Object System.Text.UTF8Encoding($false)))
        }
        # Windows PowerShell 5.1 讀腳本要有 BOM，否則中文註解會弄壞程式。
        [System.IO.File]::WriteAllText("$root\Watch-Overlay.ps1", $watcher, (New-Object System.Text.UTF8Encoding($true)))
        # 讓上一個觀察腳本結束，並把它的記錄改名留著。
        Set-Content -LiteralPath "$work\overlay.stop" -Value 'x'
        Start-Sleep -Milliseconds 500
        if (Test-Path -LiteralPath "$work\overlay.log") {
            Rename-Item -LiteralPath "$work\overlay.log" -NewName ('overlay-{0}.log' -f (Get-Date -Format 'yyyyMMdd-HHmmss'))
        }
    } -ArgumentList $GuestRoot, $GuestData, $GuestWork, $DefaultSettings, $watcher

    $running = Invoke-Command -Session $session -ScriptBlock { [bool](Get-Process ForgotShift -ErrorAction SilentlyContinue) }
    if (-not $running) {
        Start-GuestProgram -Session $session -FilePath $GuestExe -Arguments "--data-dir $GuestData"
    }
    Start-GuestProgram -Session $session -Hidden -FilePath 'powershell.exe' -Arguments "-NoProfile -ExecutionPolicy Bypass -File $GuestRoot\Watch-Overlay.ps1"

    # 觀察腳本第一次要編譯一小段 C#，在剛裝好的虛擬機上可能要幾十秒。
    $deadline = (Get-Date).AddSeconds($TimeoutSeconds)
    do {
        Start-Sleep -Seconds $PollSeconds
        $state = Invoke-Command -Session $session -ScriptBlock {
            param($work)
            [pscustomobject]@{
                ForgotShift = [bool](Get-Process ForgotShift -ErrorAction SilentlyContinue)
                Watcher = (Test-Path -LiteralPath "$work\overlay.log") -and [bool](Select-String -LiteralPath "$work\overlay.log" -Pattern ' start$' -Quiet)
            }
        } -ArgumentList $GuestWork
    } while (-not ($state.ForgotShift -and $state.Watcher) -and (Get-Date) -lt $deadline)
    if (-not $state.ForgotShift) { throw 'ForgotShift 在虛擬機裡沒有啟動。' }
    if (-not $state.Watcher) { throw '觀察提示框的腳本沒有開始記錄。' }
    'ForgotShift（正常模式）與觀察提示框的腳本都在執行'
} finally {
    Remove-PSSession $session
}
