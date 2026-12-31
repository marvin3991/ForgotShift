<#
.SYNOPSIS
在測試用虛擬機裡擷取全彩的畫面（可以連拍），把圖檔拿回主機。

.DESCRIPTION
VmInput.psm1 的 Save-VmScreenshot 是從主機經由 Hyper-V 擷取，只有 16 位元色，漸層會出現色階，適合用來確認狀態。
要放進 README 的圖用這一支：它在虛擬機登入的桌面上執行 guest\Save-Screen.ps1，拍到的是全彩、實際像素的畫面。

做的事，依序：
1. 把 guest\Save-Screen.ps1 寫進虛擬機（每次都重寫，確保是這個 repo 現在的版本）。
2. 在虛擬機的桌面上啟動它（不顯示視窗、不搶焦點）。
3. 等它拍完，把圖檔與每一張的 .json 壓成一包拿回主機，解開到 OutDir\<Name>，再把虛擬機裡的那一份刪掉。

要一邊拍一邊從主機送鍵（例如錄示範動畫）時分兩次呼叫：先加 -StartOnly 啟動（用 -DelayMs 留時間），
送完按鍵之後再加 -CollectOnly 把結果拿回來。

.EXAMPLE
pwsh -NoProfile -File tools\vm\Save-GuestScreen.ps1 -Name hint -OutDir D:\ForgotShift-VM\shots
#>
param(
    [string]$VMName = 'ForgotShiftTest',
    # 這一批的名稱，只能用英數字、連字號與底線。
    [Parameter(Mandatory)][ValidatePattern('^[A-Za-z0-9_-]+$')][string]$Name,
    # 主機上放結果的資料夾。
    [Parameter(Mandatory)][string]$OutDir,
    [int]$Count = 1,
    [int]$IntervalMs = 100,
    [int]$DelayMs = 0,
    # 只拍這一塊（虛擬機畫面的實際像素）。不給 Width 與 Height 就拍整個螢幕。
    [int]$X = 0,
    [int]$Y = 0,
    [int]$Width = 0,
    [int]$Height = 0,
    [switch]$StartOnly,
    [switch]$CollectOnly,
    [int]$TimeoutSeconds = 180
)
chcp 65001 > $null
[Console]::OutputEncoding = [System.Text.Encoding]::UTF8
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

if ($StartOnly -and $CollectOnly) { throw '-StartOnly 和 -CollectOnly 不能一起用。' }
# 先確認主機上放得下，才不會拍完了才發現不能放。
$target = Join-Path $OutDir $Name
if (Test-Path -LiteralPath $target) { throw "主機上已經有 $target。這支腳本不會覆蓋它；請換一個 Name，或自己先移走。" }
$PollMs = 500
# 虛擬機裡的位置。
$GuestRoot = 'C:\ForgotShift'
$GuestScript = "$GuestRoot\Save-Screen.ps1"
$GuestShots = "$GuestRoot\work\shots\$Name"
$GuestArchive = "$GuestRoot\work\shots\$Name.zip"

Import-Module (Join-Path $PSScriptRoot 'VmGuest.psm1') -Force
$session = New-GuestSession -VMName $VMName
try {
    if (-not $CollectOnly) {
        $script = [System.IO.File]::ReadAllText((Join-Path $PSScriptRoot 'guest\Save-Screen.ps1')).TrimStart([char]0xFEFF)
        Invoke-Command -Session $session -ScriptBlock {
            param($path, $text, $shots, $archive)
            # Windows PowerShell 5.1 讀腳本要有 BOM，否則中文註解會弄壞程式。
            [System.IO.File]::WriteAllText($path, $text, (New-Object System.Text.UTF8Encoding($true)))
            # 同名的上一批是這支腳本自己留下的，先清掉，才不會把舊圖當成新圖。
            if (Test-Path -LiteralPath $shots) { Remove-Item -LiteralPath $shots -Recurse -Force }
            if (Test-Path -LiteralPath $archive) { Remove-Item -LiteralPath $archive -Force }
        } -ArgumentList $GuestScript, $script, $GuestShots, $GuestArchive
        $arguments = "-NoProfile -ExecutionPolicy Bypass -File $GuestScript -OutDir $GuestShots -Name $Name -Count $Count -IntervalMs $IntervalMs -DelayMs $DelayMs -X $X -Y $Y -Width $Width -Height $Height"
        Start-GuestProgram -Session $session -Hidden -FilePath 'powershell.exe' -Arguments $arguments
        "已在虛擬機啟動擷取：$Name（$Count 張，間隔 $IntervalMs 毫秒，先等 $DelayMs 毫秒）"
        if ($StartOnly) { return }
    }

    $deadline = (Get-Date).AddSeconds($TimeoutSeconds)
    do {
        $done = Invoke-Command -Session $session -ScriptBlock { param($path) Test-Path -LiteralPath $path } -ArgumentList "$GuestShots\$Name.done"
        if ($done) { break }
        Start-Sleep -Milliseconds $PollMs
    } while ((Get-Date) -lt $deadline)
    if (-not $done) { throw "等了 $TimeoutSeconds 秒，虛擬機裡的擷取還沒有完成（$GuestShots）。" }

    $guestCount = Invoke-Command -Session $session -ScriptBlock {
        param($shots, $archive)
        Compress-Archive -Path "$shots\*" -DestinationPath $archive -Force
        @(Get-ChildItem -LiteralPath $shots -Filter *.png).Count
    } -ArgumentList $GuestShots, $GuestArchive

    New-Item -ItemType Directory -Path $target -Force | Out-Null
    $localArchive = Join-Path $target "$Name.zip"
    Copy-Item -FromSession $session -Path $GuestArchive -Destination $localArchive
    Expand-Archive -LiteralPath $localArchive -DestinationPath $target
    Remove-Item -LiteralPath $localArchive -Force
    $localCount = @(Get-ChildItem -LiteralPath $target -Filter *.png).Count
    if ($localCount -ne $guestCount) { throw "虛擬機裡有 $guestCount 張，拿回來的只有 $localCount 張。" }

    Invoke-Command -Session $session -ScriptBlock {
        param($shots, $archive)
        Remove-Item -LiteralPath $shots -Recurse -Force
        Remove-Item -LiteralPath $archive -Force
    } -ArgumentList $GuestShots, $GuestArchive
    "拿回 $localCount 張，放在 $target"
} finally {
    Remove-PSSession $session
}
