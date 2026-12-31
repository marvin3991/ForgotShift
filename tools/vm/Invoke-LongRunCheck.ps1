<#
.SYNOPSIS
等虛擬機裡的 ForgotShift 連續執行滿指定的時數，再量一次資源並確認提示、擋 Enter、轉換都還正常。

.DESCRIPTION
用在「放著跑 8 小時」的長時間測試。做的事，依序：
1. 讀虛擬機裡 ForgotShift 的啟動時間，等到滿 AfterHours 小時。期間不碰虛擬機。
2. 量一次：程序是不是同一個、10 秒內用了多少 CPU 時間、記憶體、控制代碼、執行緒、
   它名下的 TCP 連線與 UDP 端點、記錄檔每一行是不是只有時間、模組、代碼、數字。
3. 功能確認：點一下虛擬機畫面上的輸入框，打一段會被擋 Enter 的亂碼，按三次 Enter
   （擋下、轉換、送出），從觀察腳本的記錄看提示框有沒有依序出現「提示、擋下、已轉換」。
   第一次沒有出現提示時，當成輸入法在中文模式：按 Esc、按一下 Shift 再試一次。

開始前要先跑過 Start-TestSession.ps1，而且要點的輸入框所在的程式要在「擋 Enter 的程式」清單裡
（例如 Edge 開著 tools\enter-test.html）。結果印在畫面上；要留存就自己導到檔案。

.EXAMPLE
pwsh -NoProfile -File tools\vm\Invoke-LongRunCheck.ps1 -ClickX 790 -ClickY 380
#>
param(
    [string]$VMName = 'ForgotShiftTest',
    [double]$AfterHours = 8,
    # 輸入框裡的一點（虛擬機畫面的像素）。
    [Parameter(Mandatory)][int]$ClickX,
    [Parameter(Mandatory)][int]$ClickY,
    # 四個音節的亂碼（明天早上），在擋 Enter 的程式裡會被擋下。
    [string]$Keys = 'au/6wu0 yl3g;4',
    [int]$Seed = 8
)
chcp 65001 > $null
[Console]::OutputEncoding = [System.Text.Encoding]::UTF8
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

# 量 CPU 用量時，兩次讀數之間隔幾秒。
$CpuSampleSeconds = 10
# 打完字之後等提示框出現的時間。
$HintWaitMs = 2500
# 記錄檔每一行應該長這樣：時間、模組、代碼，後面最多一個數字。
$LogLinePattern = '^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}Z [a-z]+ [A-Z]\d{3}( \d+)?$'

Import-Module (Join-Path $PSScriptRoot 'VmInput.psm1') -Force
Import-Module (Join-Path $PSScriptRoot 'VmGuest.psm1') -Force

# ---- 1. 等到滿時數 ----
$session = New-GuestSession -VMName $VMName
try {
    $start = Invoke-Command -Session $session -ScriptBlock {
        $process = Get-Process ForgotShift -ErrorAction SilentlyContinue | Select-Object -First 1
        if ($process) { [pscustomobject]@{ Id = $process.Id; StartTime = $process.StartTime } }
    }
} finally {
    Remove-PSSession $session
}
if (-not $start) { throw '虛擬機裡的 ForgotShift 沒有在執行。' }
$target = $start.StartTime.AddHours($AfterHours)
"ForgotShift（PID $($start.Id)）在 $($start.StartTime.ToString('yyyy-MM-dd HH:mm:ss')) 啟動；等到 $($target.ToString('yyyy-MM-dd HH:mm:ss'))（滿 $AfterHours 小時）"
$wait = $target - (Get-Date)
if ($wait.TotalSeconds -gt 0) { Start-Sleep -Seconds ([int][math]::Ceiling($wait.TotalSeconds)) }

# ---- 2. 量一次 ----
$keyboard = Get-VmDevice -VMName $VMName -Kind Keyboard
$mouse = Get-VmDevice -VMName $VMName -Kind Mouse
$session = New-GuestSession -VMName $VMName
try {
    $snapshot = Invoke-Command -Session $session -ScriptBlock {
        param($expectedId, $sampleSeconds, $pattern)
        $process = Get-Process ForgotShift -ErrorAction SilentlyContinue | Select-Object -First 1
        if (-not $process) { return 'ForgotShift 已經不在執行了' }
        $cpuBefore = $process.TotalProcessorTime.TotalMilliseconds
        Start-Sleep -Seconds $sampleSeconds
        $process.Refresh()
        $cpuMs = $process.TotalProcessorTime.TotalMilliseconds - $cpuBefore
        $tcp = @(Get-NetTCPConnection -OwningProcess $process.Id -ErrorAction SilentlyContinue).Count
        $udp = @(Get-NetUDPEndpoint -OwningProcess $process.Id -ErrorAction SilentlyContinue).Count
        $lines = @(Get-Content C:\ForgotShift\data\logs\*.log -ErrorAction SilentlyContinue)
        $bad = @($lines | Where-Object { $_ -notmatch $pattern }).Count
        @(
            "現在 $(Get-Date -Format 'yyyy-MM-dd HH:mm:ss')；程序 PID $($process.Id)（和開始時相同：$($process.Id -eq $expectedId)），已執行 $([math]::Round(((Get-Date) - $process.StartTime).TotalHours, 2)) 小時"
            "$sampleSeconds 秒內的 CPU 時間 $([math]::Round($cpuMs)) 毫秒；累計 $([math]::Round($process.TotalProcessorTime.TotalSeconds, 1)) 秒"
            "工作集 $([math]::Round($process.WorkingSet64 / 1MB, 1)) MB，私用記憶體 $([math]::Round($process.PrivateMemorySize64 / 1MB, 1)) MB，控制代碼 $($process.HandleCount) 個，執行緒 $($process.Threads.Count) 條"
            "TCP 連線 $tcp，UDP 端點 $udp"
            "記錄檔 $($lines.Count) 行，格式不符的 $bad 行；最後 3 行：$(($lines | Select-Object -Last 3) -join ' | ')"
        )
    } -ArgumentList $start.Id, $CpuSampleSeconds, $LogLinePattern
    $snapshot

    # ---- 3. 功能確認 ----
    function Get-OverlayLines {
        @(Invoke-Command -Session $session -ScriptBlock { Get-Content C:\ForgotShift\work\overlay.log -ErrorAction SilentlyContinue })
    }
    function Get-AppLogLines {
        @(Invoke-Command -Session $session -ScriptBlock { Get-Content C:\ForgotShift\data\logs\*.log -ErrorAction SilentlyContinue })
    }
    $enter = Get-VmKeyCode -Name Enter
    $appLogBefore = (Get-AppLogLines).Count
    Send-VmMouseClick -Mouse $mouse -X $ClickX -Y $ClickY
    Start-Sleep -Seconds 1

    $overlayBefore = (Get-OverlayLines).Count
    Send-VmText -Keyboard $keyboard -Text $Keys -Seed $Seed
    Start-Sleep -Milliseconds $HintWaitMs
    if (@((Get-OverlayLines | Select-Object -Skip $overlayBefore) -match ' shown ').Count -eq 0) {
        '第一次打字沒有提示，當成中文模式：按 Esc、按一下 Shift 之後再打一次'
        Send-VmKey -Keyboard $keyboard -Vk (Get-VmKeyCode -Name Esc)
        Start-Sleep -Milliseconds 500
        Send-VmKey -Keyboard $keyboard -Vk (Get-VmKeyCode -Name Shift) -HoldMs 80
        Start-Sleep -Seconds 1
        $overlayBefore = (Get-OverlayLines).Count
        Send-VmText -Keyboard $keyboard -Text $Keys -Seed ($Seed + 1)
        Start-Sleep -Milliseconds $HintWaitMs
    }
    foreach ($pauseMs in 1500, 3000, 1500) {
        Send-VmKey -Keyboard $keyboard -Vk $enter
        Start-Sleep -Milliseconds $pauseMs
    }
    $events = @(Get-OverlayLines | Select-Object -Skip $overlayBefore)
    $sizes = @($events -match ' shown ' | ForEach-Object { ($_ -split ',')[-2..-1] -join 'x' })
    "功能確認：打 $Keys 再按三次 Enter。提示框依序出現的大小：$($sizes -join ' → ')（預期三種：提示、擋下、已轉換）"
    $events | ForEach-Object { "  $_" }
    "ForgotShift 記錄檔新增：[$((Get-AppLogLines | Select-Object -Skip $appLogBefore) -join ' | ')]"
} finally {
    Remove-PSSession $session
}
