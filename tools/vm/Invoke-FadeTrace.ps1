<#
.SYNOPSIS
在測試用虛擬機裡量提示框出現與消失時，畫面上的顏色花多久、分幾步變化。

.DESCRIPTION
用來確認提示框是淡入淡出，還是直接跳出與消失。做的事，依序：
1. 把 guest\Trace-OverlayFade.ps1 寫進虛擬機並啟動，等它開始記錄。
2. 點記事本的文字區，按一下 Shift 切到英文模式（NoShiftTap 可以略過）。
3. 打 su3cl3（提示框出現）、按 Esc（消失）、按 Enter 換行、再打 su3cl3（出現）、
   連按兩下 Shift（內容換成「已轉成中文」，4 秒後消失）。
4. 取回記錄，把靠在一起的顏色變化算成一次，列出每一次花了幾毫秒、經過哪些亮度。

直接跳出的話，一次變化只有一步；淡入淡出的話會有好幾步，花的時間接近設定的淡入淡出時間。

要先用 Start-TestSession.ps1 讓 ForgotShift 在虛擬機裡執行；記事本要開著、在最上層，文字區是空的。
按鍵是從主機經由 Hyper-V 的虛擬鍵盤送的，不是真人打字。

.EXAMPLE
pwsh -NoProfile -File tools\vm\Invoke-FadeTrace.ps1 -Name fade1
#>
param(
    [string]$VMName = 'ForgotShiftTest',
    # 這一次量測的名稱，用在記錄檔的檔名。
    [string]$Name = (Get-Date -Format 'yyyyMMdd-HHmmss'),
    # 記事本文字區裡的一點。
    [int]$ClickX = 770,
    [int]$ClickY = 600,
    # 不先按一下 Shift（輸入法已經在英文模式時用）。
    [switch]$NoShiftTap,
    [string]$OutDir = 'D:\ForgotShift-VM\logs\fade'
)
chcp 65001 > $null
[Console]::OutputEncoding = [System.Text.Encoding]::UTF8
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

# 虛擬機端記錄多久。下面送按鍵的步驟加起來約 17 秒，留一點餘裕。
$TraceSeconds = 25
# 等虛擬機端的腳本開始、結束的時間上限。它第一次執行要編譯一小段 C#，在剛開機的虛擬機上可能要幾十秒。
$TraceTimeoutSeconds = 240
# 兩次顏色變化相隔不到這麼久，就算同一次出現或消失。淡入淡出設定是 167 毫秒，兩次操作之間至少隔 1 秒。
$BurstGapMs = 400
# 打完字之後等多久再做下一步（留時間讓提示框出現並淡入完）。
$AfterTypingMs = 2000
# 按 Esc、Enter 之後等多久。
$AfterKeyMs = 1500
# 連按兩下 Shift 之後等多久：「已轉成中文」顯示 4 秒才消失，再留時間淡出。
$AfterConvertMs = 6500
$GuestRoot = 'C:\ForgotShift'
$GuestLog = "$GuestRoot\work\fade.log"

Import-Module (Join-Path $PSScriptRoot 'VmInput.psm1') -Force
Import-Module (Join-Path $PSScriptRoot 'VmGuest.psm1') -Force
if (-not (Test-Path -LiteralPath $OutDir)) { New-Item -ItemType Directory -Path $OutDir | Out-Null }
function Get-Stamp { Get-Date -Format 'HH:mm:ss.fff' }

$keyboard = Get-VmDevice -VMName $VMName -Kind Keyboard
$mouse = Get-VmDevice -VMName $VMName -Kind Mouse
$shift = Get-VmKeyCode -Name Shift
$session = New-GuestSession -VMName $VMName
try {
    $tracer = [System.IO.File]::ReadAllText((Join-Path $PSScriptRoot 'guest\Trace-OverlayFade.ps1')).TrimStart([char]0xFEFF)
    $running = Invoke-Command -Session $session -ScriptBlock {
        param($root, $log, $tracer)
        # Windows PowerShell 5.1 讀腳本要有 BOM，否則中文註解會弄壞程式。
        [System.IO.File]::WriteAllText("$root\Trace-OverlayFade.ps1", $tracer, (New-Object System.Text.UTF8Encoding($true)))
        Remove-Item -LiteralPath $log -ErrorAction SilentlyContinue
        [bool](Get-Process ForgotShift -ErrorAction SilentlyContinue)
    } -ArgumentList $GuestRoot, $GuestLog, $tracer
    if (-not $running) { throw 'ForgotShift 沒有在虛擬機裡執行。先跑 Start-TestSession.ps1。' }

    "[$(Get-Stamp)] 點輸入框 $ClickX,$ClickY"
    Send-VmMouseClick -Mouse $mouse -X $ClickX -Y $ClickY
    Start-Sleep -Seconds 1

    Start-GuestProgram -Session $session -Hidden -FilePath 'powershell.exe' -Arguments "-NoProfile -ExecutionPolicy Bypass -File $GuestRoot\Trace-OverlayFade.ps1 -LogPath $GuestLog -Seconds $TraceSeconds"
    $deadline = (Get-Date).AddSeconds($TraceTimeoutSeconds)
    do {
        Start-Sleep -Milliseconds 500
        $started = Invoke-Command -Session $session -ScriptBlock { param($log) Test-Path -LiteralPath $log } -ArgumentList $GuestLog
    } while (-not $started -and (Get-Date) -lt $deadline)
    if (-not $started) { throw '虛擬機端的腳本沒有開始記錄。' }
    "[$(Get-Stamp)] 開始記錄"

    if (-not $NoShiftTap) {
        "[$(Get-Stamp)] 按一下 Shift"
        Send-VmKey -Keyboard $keyboard -Vk $shift -HoldMs 100
        Start-Sleep -Milliseconds 1100
    }
    "[$(Get-Stamp)] 打 su3cl3（第一次）"
    Send-VmText -Keyboard $keyboard -Text 'su3cl3' -Seed 1
    Start-Sleep -Milliseconds $AfterTypingMs
    "[$(Get-Stamp)] 按 Esc"
    Send-VmKey -Keyboard $keyboard -Vk (Get-VmKeyCode -Name Esc)
    Start-Sleep -Milliseconds $AfterKeyMs
    "[$(Get-Stamp)] 按 Enter"
    Send-VmKey -Keyboard $keyboard -Vk (Get-VmKeyCode -Name Enter)
    Start-Sleep -Milliseconds $AfterKeyMs
    "[$(Get-Stamp)] 打 su3cl3（第二次）"
    Send-VmText -Keyboard $keyboard -Text 'su3cl3' -Seed 2
    Start-Sleep -Milliseconds $AfterTypingMs
    "[$(Get-Stamp)] 連按兩下 Shift"
    Send-VmKey -Keyboard $keyboard -Vk $shift
    Send-VmKey -Keyboard $keyboard -Vk $shift
    Start-Sleep -Milliseconds $AfterConvertMs

    $deadline = (Get-Date).AddSeconds($TraceTimeoutSeconds)
    do {
        Start-Sleep -Seconds 1
        $lines = @(Invoke-Command -Session $session -ScriptBlock { param($log) Get-Content -LiteralPath $log -Encoding UTF8 } -ArgumentList $GuestLog)
    } while ($lines[-1] -ne 'done' -and (Get-Date) -lt $deadline)
    if ($lines[-1] -ne 'done') { throw '虛擬機端的腳本沒有結束。' }
} finally {
    Remove-PSSession $session
}

$logPath = Join-Path $OutDir "$Name-fade.log"
[System.IO.File]::WriteAllLines($logPath, $lines, (New-Object System.Text.UTF8Encoding($false)))
"記錄：$logPath（$($lines.Count) 行）"
if ($lines -contains 'no-window') { throw '虛擬機裡找不到提示框的視窗。' }

# 每一行：第幾毫秒、視窗有沒有顯示、紅、綠、藍、讀的是哪一點。
$changes = @(foreach ($line in $lines) {
    if ($line -match '^(\d+) ([01]) (\d+) (\d+) (\d+) (-?\d+,-?\d+)$') {
        [pscustomobject]@{
            At = [int]$Matches[1]
            Visible = $Matches[2] -eq '1'
            # 三個顏色的平均，當成亮度。
            Level = [int][math]::Round(([int]$Matches[3] + [int]$Matches[4] + [int]$Matches[5]) / 3)
            Point = $Matches[6]
        }
    }
})
$summary = $lines | Where-Object { $_ -match '^samples (\d+) (\d+)$' } | Select-Object -First 1
if ($summary -match '^samples (\d+) (\d+)$' -and [int]$Matches[1] -gt 0) {
    "讀了 $($Matches[1]) 次，平均每 $([math]::Round([int]$Matches[2] / [int]$Matches[1], 1)) 毫秒一次；顏色或顯示狀態變了 $($changes.Count) 次"
}
if ($changes.Count -eq 0) { throw '提示框沒有出現過：沒有任何顏色紀錄。' }

# 把相隔不到 BurstGapMs 的變化算成同一次。
$bursts = @()
$current = @()
foreach ($change in $changes) {
    if ($current.Count -gt 0 -and $change.At - $current[-1].At -ge $BurstGapMs) {
        $bursts += , $current
        $current = @()
    }
    $current += $change
}
if ($current.Count -gt 0) { $bursts += , $current }

$number = 0
$before = $null
foreach ($burst in $bursts) {
    $number++
    $first = $burst[0]
    $last = $burst[-1]
    $levels = @($burst | ForEach-Object { $_.Level })
    $from = if ($before) { "$($before.Level) → " } else { '' }
    $shown = if ($before -and $before.Visible -ne $last.Visible) { if ($last.Visible) { '視窗出現' } else { '視窗拿掉' } } elseif (-not $before) { '視窗出現' } else { '視窗一直顯示' }
    "第 $number 次：第 $($first.At) 毫秒起，花了 $($last.At - $first.At) 毫秒，$($burst.Count) 步，$shown；亮度 $from$($levels -join ' → ')"
    $before = $last
}
