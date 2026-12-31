<#
.SYNOPSIS
在測試用虛擬機的記事本裡打一批文字，數提示框出現幾次、Enter 有沒有被擋下。

.DESCRIPTION
用在兩項測試：英文模式正常打 500 個英文字、中文模式正常打 500 個中文字。
每一行打完按 Enter。中文模式下每一行是注音的按鍵，打完先按一次 Enter 讓輸入法送出，再按一次換行。

開始前要先跑過 Start-TestSession.ps1，而且記事本已經開著測試檔、視窗在預設的位置。
這支腳本會先點一下記事本取得焦點、清空內容，再用 ForgotShift 自己的提示框判斷目前是中文還是英文模式，切到要的模式。

結果：送出幾行、存檔後讀回幾行（少的就是 Enter 沒有換行）、期間提示框出現幾次、ForgotShift 的記錄檔多了哪些行。
按鍵是從主機經由 Hyper-V 的虛擬鍵盤送進去的；間隔帶一點隨機值，但不能代表真人的打字節奏。

.EXAMPLE
pwsh -NoProfile -File tools\vm\Invoke-TypingRun.ps1 -Mode English -LinesPath lines.txt
#>
param(
    [string]$VMName = 'ForgotShiftTest',
    [Parameter(Mandatory)][ValidateSet('English', 'Chinese')][string]$Mode,
    # 要打的內容，一行一筆，UTF-8。中文模式時每一行是注音的按鍵（美式鍵盤的字元）。
    [Parameter(Mandatory)][string]$LinesPath,
    [string]$GuestFile = 'C:\ForgotShift\work\t1.txt',
    # 記事本文字區裡的一點（虛擬機畫面的像素），用來點一下取得焦點。
    [int]$ClickX = 500,
    [int]$ClickY = 400,
    [int]$Seed = 20261230
)
chcp 65001 > $null
[Console]::OutputEncoding = [System.Text.Encoding]::UTF8
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

# 用來試探輸入法模式的按鍵：英文模式下 ForgotShift 會對它跳提示，中文模式下會被輸入法組成字。
$ProbeKeys = 'su3cl3'
$ProbeWaitMs = 2500
$GuestWork = 'C:\ForgotShift\work'

Import-Module (Join-Path $PSScriptRoot 'VmInput.psm1') -Force
Import-Module (Join-Path $PSScriptRoot 'VmGuest.psm1') -Force

$lines = @(Get-Content -LiteralPath $LinesPath -Encoding utf8 | Where-Object { $_ -ne '' })
if ($lines.Count -eq 0) { throw "沒有要打的內容：$LinesPath" }

$keyboard = Get-VmDevice -VMName $VMName -Kind Keyboard
$mouse = Get-VmDevice -VMName $VMName -Kind Mouse
$ctrl = Get-VmKeyCode -Name Ctrl
$enter = Get-VmKeyCode -Name Enter
$esc = Get-VmKeyCode -Name Esc
$shift = Get-VmKeyCode -Name Shift
$keyA = [uint32][char]'A'
$keyS = [uint32][char]'S'

$session = New-GuestSession -VMName $VMName
try {
    function Get-OverlayLines {
        @(Invoke-Command -Session $session -ScriptBlock {
            param($work)
            $path = "$work\overlay.log"
            if (Test-Path -LiteralPath $path) { Get-Content -LiteralPath $path } else { @() }
        } -ArgumentList $GuestWork)
    }
    function Get-AppLogLines {
        @(Invoke-Command -Session $session -ScriptBlock { Get-Content C:\ForgotShift\data\logs\*.log -ErrorAction SilentlyContinue })
    }
    function Clear-Document {
        Send-VmChord -Keyboard $keyboard -Vks $ctrl, $keyA
        Start-Sleep -Milliseconds 200
        Send-VmKey -Keyboard $keyboard -Vk (Get-VmKeyCode -Name Delete)
        Start-Sleep -Milliseconds 300
    }

    if (-not (Invoke-Command -Session $session -ScriptBlock { [bool](Get-Process Notepad -ErrorAction SilentlyContinue) })) {
        throw '虛擬機裡的記事本沒有開著。'
    }

    # ---- 取得焦點、清空、切到要的模式 ----
    Send-VmMouseClick -Mouse $mouse -X $ClickX -Y $ClickY
    Start-Sleep -Milliseconds 500
    Send-VmKey -Keyboard $keyboard -Vk $esc
    Start-Sleep -Milliseconds 300
    Clear-Document

    $before = (Get-OverlayLines).Count
    Send-VmText -Keyboard $keyboard -Text $ProbeKeys -Seed $Seed
    Start-Sleep -Milliseconds $ProbeWaitMs
    $hinted = @((Get-OverlayLines | Select-Object -Skip $before) -match ' shown ').Count -gt 0
    $current = if ($hinted) { 'English' } else { 'Chinese' }
    # Esc：英文模式下是「保留原文」並收掉提示；中文模式下是取消輸入法還沒送出的字。
    Send-VmKey -Keyboard $keyboard -Vk $esc
    Start-Sleep -Milliseconds 400
    if ($current -ne $Mode) {
        Send-VmKey -Keyboard $keyboard -Vk $shift -HoldMs 80
        Start-Sleep -Milliseconds 800
    }
    Clear-Document
    "試探結果：原本是 $current 模式；現在切到 $Mode 模式"

    # ---- 打字 ----
    $overlayBefore = (Get-OverlayLines).Count
    $appLogBefore = (Get-AppLogLines).Count
    $started = Get-Date
    $keyCount = 0
    $index = 0
    foreach ($line in $lines) {
        $index++
        Send-VmText -Keyboard $keyboard -Text $line -Seed ($Seed + $index)
        $keyCount += $line.Length
        if ($Mode -eq 'Chinese') {
            # 第一次 Enter 讓輸入法把組好的字送出。
            Send-VmKey -Keyboard $keyboard -Vk $enter
            Start-Sleep -Milliseconds 250
        }
        Send-VmKey -Keyboard $keyboard -Vk $enter
        Start-Sleep -Milliseconds 350
    }
    $seconds = [math]::Round(((Get-Date) - $started).TotalSeconds)
    Start-Sleep -Seconds 2

    # ---- 讀回結果 ----
    Send-VmChord -Keyboard $keyboard -Vks $ctrl, $keyS
    Start-Sleep -Seconds 2
    $text = Get-GuestText -Session $session -Path $GuestFile
    $saved = @(($text -split "`r?`n") | Where-Object { $_ -ne '' })
    $overlayNew = @(Get-OverlayLines | Select-Object -Skip $overlayBefore)
    $appLogNew = @(Get-AppLogLines | Select-Object -Skip $appLogBefore)
    $cjk = ([regex]::Matches($text, '[\u4E00-\u9FFF]')).Count

    "送出 $($lines.Count) 行、$keyCount 個字元的按鍵，花了 $seconds 秒"
    "存檔後讀回 $($saved.Count) 行（少的行數就是沒有換行的 Enter）；全文 $($text.Length) 個字元，其中中文字 $cjk 個"
    "提示框出現 $(@($overlayNew -match ' shown ').Count) 次；記錄："
    $overlayNew | ForEach-Object { "  $_" }
    "ForgotShift 記錄檔新增 $($appLogNew.Count) 行："
    $appLogNew | ForEach-Object { "  $_" }
    if ($Mode -eq 'English') {
        $same = 0
        for ($i = 0; $i -lt [math]::Min($lines.Count, $saved.Count); $i++) { if ($lines[$i] -ceq $saved[$i]) { $same++ } }
        "和送出的內容逐行相同的有 $same 行（共 $($lines.Count) 行）"
    } else {
        "各行的字數：$(($saved | ForEach-Object { $_.Length }) -join '、')"
    }
} finally {
    Remove-PSSession $session
}
