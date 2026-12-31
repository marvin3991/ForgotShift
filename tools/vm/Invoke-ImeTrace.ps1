<#
.SYNOPSIS
在虛擬機裡一邊追蹤輸入法模式，一邊照固定的順序送鍵，把追蹤記錄拿回主機並列出重點。

.DESCRIPTION
用來查轉換時輸入法沒切成功（E402）這一類和時間有關的問題。通常接在 Start-ColdBoot.ps1 之後執行。
做的事，依序：
1. 點一下輸入框，啟動虛擬機裡的 guest\Trace-ImeSwitch.ps1（Plan 的寫法見那支腳本）。
2. 等 TraceLeadSeconds 秒，讓追蹤腳本編譯完成並開始記錄。
3. 送鍵：按一下 Shift（把開機後預設的中文模式切成英文）、打 su3cl3。
   Mode 是 Convert 時再連按兩下 Shift，讓 ForgotShift 真的轉換一次。
4. 等追蹤寫出記錄，連同這段時間的提示框記錄、ForgotShift 的記錄檔一起拿回來。

兩種 Mode：
  Convert  ForgotShift 要在執行。Plan 用只讀的步驟，例如 read:4000:10（約 64 秒），涵蓋整段送鍵。
  Direct   由追蹤腳本自己送刪字、文字或切換。Plan 開頭要有一段比送鍵時間長的 sleep，
           例如 read:20:10,sleep:25000,read:10:10,back:6,text:4F60+597D,read:200:10。
           預設不能有 ForgotShift 在執行；要看它在場時的差別就加 AllowForgotShift。

印出的重點：每一個不是 read 的步驟、模式數值改變的地方、花超過 SlowCallMs 毫秒的呼叫。
「timeout」表示輸入框所在的程式在 50 毫秒內沒有回應。

.EXAMPLE
pwsh -NoProfile -File tools\vm\Invoke-ImeTrace.ps1 -Name run1 -Mode Convert -Plan read:4000:10 -ClickX 770 -ClickY 600
#>
param(
    # 這一次量測的名稱，用在記錄與擷取畫面的檔名。
    [Parameter(Mandatory)][ValidatePattern('^[A-Za-z0-9_-]+$')][string]$Name,
    [Parameter(Mandatory)][ValidateSet('Convert', 'Direct')][string]$Mode,
    [Parameter(Mandatory)][string]$Plan,
    # 輸入框裡的一點（虛擬機畫面的像素）。
    [Parameter(Mandatory)][int]$ClickX,
    [Parameter(Mandatory)][int]$ClickY,
    # 啟動追蹤之後等多久才開始送鍵。2026-12-31 量到的編譯時間是 1.5 到 14.4 秒（7 次開機）。
    [int]$TraceLeadSeconds = 30,
    [switch]$AllowForgotShift,
    # 不按「切到英文」的那一下 Shift。
    [switch]$NoShiftTap,
    # 不打 su3cl3（ForgotShift 就不會顯示提示）。
    [switch]$NoTyping,
    # 連按兩下 Shift 之後馬上接著打的字，用來看轉換期間暫存的按鍵最後怎麼出現。只用在 Convert。
    [string]$ThenType = '',
    # 轉換之後過幾秒按還原快捷鍵 Ctrl+Alt+U；0 表示不按。只用在 Convert。
    [int]$UndoAfterSeconds = 0,
    [string]$VMName = 'ForgotShiftTest',
    [string]$OutDir = 'D:\ForgotShift-VM\logs\cold-boot'
)
chcp 65001 > $null
[Console]::OutputEncoding = [System.Text.Encoding]::UTF8
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

# 打完 su3cl3 之後等多久再連按兩下 Shift（留時間讓提示框出現）。
$BeforeConvertMs = 4400
# 等追蹤腳本寫出記錄的時間上限。
$TraceTimeoutSeconds = 240
# 讀或寫輸入法模式的呼叫超過這個時間就列出來。暖機後量到的都在 1 毫秒以內。
$SlowCallMs = 5
$ScreenWidth = 1920
$ScreenHeight = 1080

Import-Module (Join-Path $PSScriptRoot 'VmInput.psm1') -Force
Import-Module (Join-Path $PSScriptRoot 'VmGuest.psm1') -Force
if (-not (Test-Path -LiteralPath $OutDir)) { New-Item -ItemType Directory -Path $OutDir | Out-Null }
function Get-Stamp { Get-Date -Format 'HH:mm:ss.fff' }

$keyboard = Get-VmDevice -VMName $VMName -Kind Keyboard
$mouse = Get-VmDevice -VMName $VMName -Kind Mouse
$shift = Get-VmKeyCode -Name Shift
$session = New-GuestSession -VMName $VMName
try {
    # 主機與虛擬機的時鐘差多少：送鍵的時間是主機的，追蹤與提示框的時間是虛擬機的。
    $before = Get-Date
    $guestNow = Invoke-Command -Session $session -ScriptBlock { Get-Date }
    $after = Get-Date
    $half = ($after - $before).TotalMilliseconds / 2
    $offsetMs = ($guestNow - $before.AddMilliseconds($half)).TotalMilliseconds
    "時鐘：虛擬機比主機快 $([math]::Round($offsetMs)) 毫秒（誤差 ±$([math]::Round($half)) 毫秒）"

    $start = Invoke-Command -Session $session -ScriptBlock {
        Remove-Item -LiteralPath C:\ForgotShift\work\ime-trace.log -ErrorAction SilentlyContinue
        [pscustomobject]@{
            Overlay = @(Get-Content C:\ForgotShift\work\overlay.log -ErrorAction SilentlyContinue).Count
            AppLog = @(Get-Content C:\ForgotShift\data\logs\*.log -ErrorAction SilentlyContinue).Count
            ForgotShift = [bool](Get-Process ForgotShift -ErrorAction SilentlyContinue)
            UptimeSeconds = [math]::Round(((Get-Date) - (Get-CimInstance Win32_OperatingSystem).LastBootUpTime).TotalSeconds)
        }
    }
    "開始前：開機後 $($start.UptimeSeconds) 秒，ForgotShift 執行中：$($start.ForgotShift)"
    if ($Mode -eq 'Convert' -and -not $start.ForgotShift) { throw 'Convert 需要 ForgotShift 在執行。' }
    if ($Mode -eq 'Direct' -and $start.ForgotShift -and -not $AllowForgotShift) {
        throw 'Direct 預設不能有 ForgotShift 在執行。要看它在場時的差別就加 -AllowForgotShift。'
    }

    "[$(Get-Stamp)] 點輸入框 $ClickX,$ClickY"
    Send-VmMouseClick -Mouse $mouse -X $ClickX -Y $ClickY
    Start-Sleep -Seconds 1

    "[$(Get-Stamp)] 啟動追蹤：$Plan"
    Start-GuestProgram -Session $session -Hidden -FilePath 'powershell.exe' -Arguments "-NoProfile -ExecutionPolicy Bypass -File C:\ForgotShift\Trace-ImeSwitch.ps1 -Plan $Plan"
    Start-Sleep -Seconds $TraceLeadSeconds

    if (-not $NoShiftTap) {
        "[$(Get-Stamp)] 按一下 Shift"
        Send-VmKey -Keyboard $keyboard -Vk $shift -HoldMs 100
        Start-Sleep -Milliseconds 1100
    }
    if (-not $NoTyping) {
        "[$(Get-Stamp)] 打 su3cl3"
        Send-VmText -Keyboard $keyboard -Text 'su3cl3' -Seed 1
    }
    if ($Mode -eq 'Convert') {
        Start-Sleep -Milliseconds $BeforeConvertMs
        "[$(Get-Stamp)] 連按兩下 Shift"
        Send-VmKey -Keyboard $keyboard -Vk $shift
        Send-VmKey -Keyboard $keyboard -Vk $shift
        if ($ThenType) {
            "[$(Get-Stamp)] 接著打 $ThenType"
            Send-VmText -Keyboard $keyboard -Text $ThenType -Seed 2
        }
        if ($UndoAfterSeconds -gt 0) {
            Start-Sleep -Seconds $UndoAfterSeconds
            "[$(Get-Stamp)] 按 Ctrl+Alt+U"
            Send-VmChord -Keyboard $keyboard -Vks @((Get-VmKeyCode -Name Ctrl), (Get-VmKeyCode -Name Alt), [uint32][char]'U')
        }
    }

    $deadline = (Get-Date).AddSeconds($TraceTimeoutSeconds)
    do {
        Start-Sleep -Seconds 3
        $done = Invoke-Command -Session $session -ScriptBlock { Test-Path -LiteralPath C:\ForgotShift\work\ime-trace.log }
    } while (-not $done -and (Get-Date) -lt $deadline)
    if (-not $done) { throw "等了 $TraceTimeoutSeconds 秒，追蹤腳本沒有寫出記錄。" }
    Start-Sleep -Seconds 1

    $result = Invoke-Command -Session $session -ScriptBlock {
        param($overlayBefore, $appLogBefore)
        [pscustomobject]@{
            Trace = @(Get-Content -LiteralPath C:\ForgotShift\work\ime-trace.log -Encoding UTF8)
            Overlay = @(Get-Content C:\ForgotShift\work\overlay.log -ErrorAction SilentlyContinue | Select-Object -Skip $overlayBefore)
            AppLog = @(Get-Content C:\ForgotShift\data\logs\*.log -ErrorAction SilentlyContinue | Select-Object -Skip $appLogBefore)
        }
    } -ArgumentList $start.Overlay, $start.AppLog
} finally {
    Remove-PSSession $session
}

$tracePath = Join-Path $OutDir "$Name-trace.log"
[System.IO.File]::WriteAllLines($tracePath, [string[]]$result.Trace, (New-Object System.Text.UTF8Encoding($false)))
"追蹤 $($result.Trace.Count) 行：$tracePath"
"標頭：$($result.Trace[0])"

'追蹤的重點（開始的毫秒、步驟、結果）：'
$previous = $null
foreach ($line in ($result.Trace | Select-Object -Skip 2)) {
    if ($line -notmatch '^\s*[\d.]+ (\S+) (.*)$') { "  $line"; continue }
    $step = $Matches[1]
    $rest = $Matches[2]
    if ($step -ne 'read') {
        "  $line"
        $previous = $null
        continue
    }
    $value = ($rest -split ' ')[0]
    $callMs = if ($rest -match '\(([\d.]+)ms\)') { [double]$Matches[1] } else { 0 }
    if ($value -ne $previous -or $callMs -gt $SlowCallMs) { "  $line" }
    $previous = $value
}
'提示框記錄新增：'
$result.Overlay | ForEach-Object { "  $_" }
"ForgotShift 記錄檔新增：[$($result.AppLog -join ' | ')]"

$shot = Join-Path $OutDir "$Name-after.png"
Save-VmScreenshot -VMName $VMName -Path $shot -Width $ScreenWidth -Height $ScreenHeight
"畫面：$shot"
