<#
.SYNOPSIS
把測試用虛擬機重新開機，準備好量「開機後第一次」才會發生的事（例如第一次轉換時輸入法沒切成功）。

.DESCRIPTION
做的事，依序：
1. （CleanNotepad）先把虛擬機裡記事本的內容清空並存檔。記事本下次啟動會還原沒存檔的內容，
   畫面上一開始就有中文字的話，就量不到「第一次出現中文字」的情況。
2. 關機、開機，等測試帳號自動登入桌面。
3. （WithForgotShift）執行 Start-TestSession.ps1，啟動 ForgotShift 與觀察提示框的腳本。
4. 把 guest\Trace-ImeSwitch.ps1 寫進虛擬機，開記事本或 Edge 的擋 Enter 測試頁，等一下之後擷取畫面。

做完要自己看一下擷取的畫面：確認要打字的地方是空的，並找出輸入框裡的一點給 Invoke-ImeTrace.ps1 點。
Edge 在重開機後可能先出現歡迎畫面或「還原頁面」的提示，要先關掉。

.EXAMPLE
pwsh -NoProfile -File tools\vm\Start-ColdBoot.ps1 -Name run1 -WithForgotShift -CleanNotepad
#>
param(
    # 這一次量測的名稱，用在擷取畫面的檔名。
    [Parameter(Mandatory)][ValidatePattern('^[A-Za-z0-9_-]+$')][string]$Name,
    [switch]$WithForgotShift,
    # 要放進虛擬機的 ForgotShift.exe。不給就用 Start-TestSession.ps1 的預設值（target\release 底下那一份）。
    [string]$ExePath = '',
    # 重開機前先清空記事本並存檔。記事本要在最上層，NotepadX、NotepadY 是它文字區裡的一點。
    [switch]$CleanNotepad,
    [int]$NotepadX = 770,
    [int]$NotepadY = 600,
    [ValidateSet('Notepad', 'Edge')][string]$App = 'Notepad',
    [string]$VMName = 'ForgotShiftTest',
    [string]$OutDir = 'D:\ForgotShift-VM\logs\cold-boot',
    [int]$TimeoutSeconds = 600
)
chcp 65001 > $null
[Console]::OutputEncoding = [System.Text.Encoding]::UTF8
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

$PollSeconds = 5
# 要求開啟程式之後，等多久再擷取畫面。市集版的記事本開機後第一次啟動比較慢。
$AppSettleSeconds = 25
# 擷取畫面的大小，要和虛擬機的解析度相同。
$ScreenWidth = 1920
$ScreenHeight = 1080
$GuestEdge = 'C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe'

Import-Module (Join-Path $PSScriptRoot 'VmInput.psm1') -Force
Import-Module (Join-Path $PSScriptRoot 'VmGuest.psm1') -Force
if (-not (Test-Path -LiteralPath $OutDir)) { New-Item -ItemType Directory -Path $OutDir | Out-Null }
function Get-Stamp { Get-Date -Format 'HH:mm:ss' }

# ---- 1. 清空記事本 ----
if ($CleanNotepad -and (Get-VM -Name $VMName).State -eq 'Running') {
    $keyboard = Get-VmDevice -VMName $VMName -Kind Keyboard
    $mouse = Get-VmDevice -VMName $VMName -Kind Mouse
    $ctrl = Get-VmKeyCode -Name Ctrl
    Send-VmMouseClick -Mouse $mouse -X $NotepadX -Y $NotepadY
    Start-Sleep -Milliseconds 800
    Send-VmChord -Keyboard $keyboard -Vks @($ctrl, [uint32][char]'A')
    Start-Sleep -Milliseconds 400
    Send-VmKey -Keyboard $keyboard -Vk (Get-VmKeyCode -Name Delete)
    Start-Sleep -Milliseconds 400
    Send-VmChord -Keyboard $keyboard -Vks @($ctrl, [uint32][char]'S')
    Start-Sleep -Seconds 2
    Save-VmScreenshot -VMName $VMName -Path (Join-Path $OutDir "$Name-clean.png") -Width $ScreenWidth -Height $ScreenHeight
    "[$(Get-Stamp)] 已清空記事本並存檔"
}

# ---- 2. 重新開機 ----
if ((Get-VM -Name $VMName).State -eq 'Running') {
    "[$(Get-Stamp)] 關機"
    Stop-VM -Name $VMName -Force
}
"[$(Get-Stamp)] 開機"
Start-VM -Name $VMName

# ---- 3. 等桌面 ----
if ($WithForgotShift) {
    $sessionArguments = @('-VMName', $VMName, '-TimeoutSeconds', $TimeoutSeconds)
    if ($ExePath) { $sessionArguments += @('-ExePath', $ExePath) }
    & pwsh -NoProfile -File (Join-Path $PSScriptRoot 'Start-TestSession.ps1') @sessionArguments
    if ($LASTEXITCODE -ne 0) { throw "Start-TestSession.ps1 失敗（結束碼 $LASTEXITCODE）。" }
} else {
    $credential = Get-GuestCredential
    $deadline = (Get-Date).AddSeconds($TimeoutSeconds)
    $ready = $false
    while (-not $ready) {
        if ((Get-Date) -gt $deadline) { throw "等了 $TimeoutSeconds 秒，虛擬機的桌面還沒準備好。" }
        try {
            $candidate = New-PSSession -VMName $VMName -Credential $credential -ErrorAction Stop
            try {
                $ready = Invoke-Command -Session $candidate -ScriptBlock {
                    [bool](Get-CimInstance Win32_ComputerSystem).UserName -and [bool](Get-Process explorer -ErrorAction SilentlyContinue)
                }
            } finally {
                Remove-PSSession $candidate
            }
        } catch {
            # 還在開機。
        }
        if (-not $ready) { Start-Sleep -Seconds $PollSeconds }
    }
    '虛擬機的桌面準備好了（沒有啟動 ForgotShift）'
}

# ---- 4. 追蹤腳本、要測的程式 ----
$tracer = [System.IO.File]::ReadAllText((Join-Path $PSScriptRoot 'guest\Trace-ImeSwitch.ps1')).TrimStart([char]0xFEFF)
$session = New-GuestSession -VMName $VMName
try {
    Invoke-Command -Session $session -ScriptBlock {
        param($tracer)
        # Windows PowerShell 5.1 讀腳本要有 BOM。
        [System.IO.File]::WriteAllText('C:\ForgotShift\Trace-ImeSwitch.ps1', $tracer, (New-Object System.Text.UTF8Encoding($true)))
        if (-not (Test-Path -LiteralPath C:\ForgotShift\work\t1.txt)) {
            [System.IO.File]::WriteAllBytes('C:\ForgotShift\work\t1.txt', [byte[]]@())
        }
        "虛擬機的開機時間 $((Get-CimInstance Win32_OperatingSystem).LastBootUpTime.ToString('yyyy-MM-dd HH:mm:ss'))"
        Get-Process ForgotShift -ErrorAction SilentlyContinue |
            ForEach-Object { "ForgotShift PID $($_.Id)，$($_.StartTime.ToString('HH:mm:ss')) 啟動" }
    } -ArgumentList $tracer
    if ($App -eq 'Edge') {
        $page = [System.IO.File]::ReadAllText((Join-Path (Split-Path -Parent (Split-Path -Parent $PSScriptRoot)) 'tools\enter-test.html'))
        Invoke-Command -Session $session -ScriptBlock {
            param($page)
            [System.IO.File]::WriteAllText('C:\ForgotShift\work\enter-test.html', $page, (New-Object System.Text.UTF8Encoding($false)))
        } -ArgumentList $page
        Start-GuestProgram -Session $session -FilePath $GuestEdge -Arguments 'C:\ForgotShift\work\enter-test.html'
    } else {
        Start-GuestProgram -Session $session -FilePath 'notepad.exe' -Arguments 'C:\ForgotShift\work\t1.txt'
    }
    "[$(Get-Stamp)] 已要求開啟 $App"
} finally {
    Remove-PSSession $session
}
Start-Sleep -Seconds $AppSettleSeconds
$shot = Join-Path $OutDir "$Name-ready.png"
Save-VmScreenshot -VMName $VMName -Path $shot -Width $ScreenWidth -Height $ScreenHeight
"[$(Get-Stamp)] 畫面：$shot"
