<#
.SYNOPSIS
讓測試用虛擬機忙起來（處理器、磁碟、防毒掃描），或把先前啟動的負載停掉，並回報目前有多忙。

.DESCRIPTION
用來看系統很忙的時候 ForgotShift 的行為，例如轉換時對方的程式沒有回應。通常接在 Start-ColdBoot.ps1 之後、
Invoke-ImeTrace.ps1 之前執行；量完再用 -Stop 執行一次，看負載是不是還在（還在，那一次才算數）並把它停掉。

三種負載可以一起用：
- CpuWorkers：啟動幾個只做計算的程序（guest\Start-CpuLoad.ps1），一個佔一顆核心。
- DiskPaths：每個資料夾啟動一個只讀檔案的程序（guest\Start-DiskLoad.ps1）。
- DefenderScan：要求 Windows 的防毒做一次快速掃描。掃描自己會結束，-Stop 不會中止它；重新開機會。

2026-12-31 量到的結果：前兩種對記事本幾乎沒有影響；防毒掃描進行中，記事本會反覆有幾百毫秒到 1 秒沒有回應。

.EXAMPLE
pwsh -NoProfile -File tools\vm\Start-GuestLoad.ps1 -DefenderScan
pwsh -NoProfile -File tools\vm\Start-GuestLoad.ps1 -Stop
#>
param(
    [int]$CpuWorkers = 0,
    [string[]]$DiskPaths = @(),
    [switch]$DefenderScan,
    # 處理器與磁碟的負載持續幾秒。在很忙的虛擬機裡，量測工具本身也會變慢，要留夠時間。
    [int]$Seconds = 900,
    # 不啟動新的負載：回報現況，並停掉先前啟動的處理器與磁碟負載。
    [switch]$Stop,
    [string]$VMName = 'ForgotShiftTest'
)
chcp 65001 > $null
[Console]::OutputEncoding = [System.Text.Encoding]::UTF8
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

# 要求掃描之後等多久再看現況，讓掃描真的開始。
$ScanStartSeconds = 10
$GuestRoot = 'C:\ForgotShift'
$GuestDefender = 'C:\Program Files\Windows Defender\MpCmdRun.exe'

Import-Module (Join-Path $PSScriptRoot 'VmGuest.psm1') -Force

# 在虛擬機裡執行：目前有多忙。量 4 秒。
$status = {
    $defender = Get-Process MsMpEng -ErrorAction SilentlyContinue | Select-Object -First 1
    $before = if ($defender) { $defender.CPU } else { 0 }
    $disk = (Get-Counter '\PhysicalDisk(_Total)\% Disk Time' -SampleInterval 2 -MaxSamples 3).CounterSamples |
        Measure-Object CookedValue -Average
    if ($defender) { $defender.Refresh() }
    $after = if ($defender) { $defender.CPU } else { 0 }
    $workers = @(Get-CimInstance Win32_Process -Filter "Name = 'powershell.exe'" |
            Where-Object { $_.CommandLine -like '*Start-CpuLoad.ps1*' -or $_.CommandLine -like '*Start-DiskLoad.ps1*' })
    $cpu = (Get-CimInstance Win32_Processor | Measure-Object LoadPercentage -Average).Average
    "負載程序 $($workers.Count) 個；處理器使用率 $cpu%；磁碟忙碌時間 $([math]::Round($disk.Average))%；" +
    "防毒程序這 4 秒用了 $([math]::Round($after - $before, 2)) 秒處理器時間；掃描指令執行中：$([bool](Get-Process MpCmdRun -ErrorAction SilentlyContinue))"
}

$session = New-GuestSession -VMName $VMName
try {
    if ($Stop) {
        "停止前：$(Invoke-Command -Session $session -ScriptBlock $status)"
        Invoke-Command -Session $session -ScriptBlock {
            # 只停這支腳本啟動的負載程序，用命令列認出來。
            Get-CimInstance Win32_Process -Filter "Name = 'powershell.exe'" |
                Where-Object { $_.CommandLine -like '*Start-CpuLoad.ps1*' -or $_.CommandLine -like '*Start-DiskLoad.ps1*' } |
                ForEach-Object { Stop-Process -Id $_.ProcessId -Force }
        }
        return
    }

    foreach ($name in 'Start-CpuLoad.ps1', 'Start-DiskLoad.ps1') {
        $text = [System.IO.File]::ReadAllText((Join-Path $PSScriptRoot "guest\$name")).TrimStart([char]0xFEFF)
        Invoke-Command -Session $session -ScriptBlock {
            param($path, $text)
            # Windows PowerShell 5.1 讀腳本要有 BOM。
            [System.IO.File]::WriteAllText($path, $text, (New-Object System.Text.UTF8Encoding($true)))
        } -ArgumentList "$GuestRoot\$name", $text
    }
    if ($DefenderScan) {
        Start-GuestProgram -Session $session -Hidden -FilePath $GuestDefender -Arguments '-Scan -ScanType 1'
        Start-Sleep -Seconds $ScanStartSeconds
    }
    for ($i = 0; $i -lt $CpuWorkers; $i++) {
        Start-GuestProgram -Session $session -Hidden -FilePath 'powershell.exe' -Arguments "-NoProfile -ExecutionPolicy Bypass -File $GuestRoot\Start-CpuLoad.ps1 -Seconds $Seconds"
    }
    foreach ($path in $DiskPaths) {
        Start-GuestProgram -Session $session -Hidden -FilePath 'powershell.exe' -Arguments "-NoProfile -ExecutionPolicy Bypass -File $GuestRoot\Start-DiskLoad.ps1 -Path $path -Seconds $Seconds"
    }
    "啟動後：$(Invoke-Command -Session $session -ScriptBlock $status)"
} finally {
    Remove-PSSession $session
}
