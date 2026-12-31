<#
.SYNOPSIS
建立測試用的 Hyper-V 虛擬機，並用答案檔無人值守安裝 Windows 11。

.DESCRIPTION
做的事，依序：
1. 檢查前提：有 Hyper-V 的管理權限、安裝用的 ISO 在、帳號密碼檔在、同名的虛擬機不存在、記憶體夠。
2. 把答案檔範本填上帳號與密碼，做成一個暫時的答案 ISO。填好的答案檔含有明文密碼，
   只存在於暫存資料夾與這個 ISO；暫存資料夾做完 ISO 就刪，ISO 在安裝結束（不論成功失敗）時刪。
3. 建立第 2 代虛擬機（不接網路），掛上安裝 ISO 與答案 ISO，開機。
4. 等到虛擬機裡的 Windows 裝好、測試帳號自動登入為止，期間定時截圖存到記錄資料夾。
5. 卸下兩片光碟，刪掉答案 ISO。
6. 暫時接上網路讓 Windows 評估版向微軟啟用（沒有啟用的評估版會顯示授權已到期），確認後把網路卡拔掉。
   這一段是把 2026-12-30 手動執行成功的指令搬進來的，還沒有跟著整支腳本重跑過。

不會覆蓋既有的虛擬機或磁碟檔：同名的虛擬機或磁碟檔已經存在就停下。
每一步都寫進 <Root>\logs\vm-setup.log。密碼不會出現在記錄檔或畫面上。

執行的帳號要在 Hyper-V Administrators 群組。帳號密碼檔由 Set-GuestCredential.ps1 產生。

.EXAMPLE
pwsh -NoProfile -File tools\vm\New-TestVm.ps1
#>
param(
    [string]$VMName = 'ForgotShiftTest',
    [string]$Root = 'D:\ForgotShift-VM',
    # 安裝用的 ISO。不給的話用 Root 底下唯一的那個 .iso（答案 ISO 除外）。
    [string]$IsoPath = '',
    [string]$CredentialPath = '',
    [string]$ComputerName = 'FSTEST-VM',
    [int]$InstallTimeoutMinutes = 90,
    # 啟用評估版時暫時接上的虛擬交換器。
    [string]$ActivationSwitch = 'Default Switch',
    [switch]$SkipActivation
)
chcp 65001 > $null
[Console]::OutputEncoding = [System.Text.Encoding]::UTF8
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

# 虛擬機的規格。Windows 11 的最低需求是 2 核心、4 GB 記憶體、64 GB 磁碟。
$ProcessorCount = 4
$MemoryStartupBytes = 4GB
# 下限不能低於 4 GB：2026-12-30 第一次設成 2 GB，Windows 只拿到約 2.3 GB、可用 405 MB，慢到記事本一分多鐘才畫出來。
$MemoryMinimumBytes = 4GB
$MemoryMaximumBytes = 6GB
$DiskSizeBytes = 64GB
# 開機後主機要留給自己的記憶體；不夠就不建。
$HostMemoryMarginBytes = 2GB
# 第 2 代虛擬機從光碟開機時會顯示「Press any key to boot from CD or DVD」幾秒鐘，這段時間要一直按鍵。
$BootKeyPressSeconds = 10
$BootKeyIntervalMs = 400
# 用來按的鍵：X。它不會觸發安裝程式裡的任何預設按鈕。
$BootKeyCode = 0x58
$PollSeconds = 30
$ScreenshotEveryPolls = 10
# 虛擬機裡第一次登入完成時寫出的檔案（見答案檔範本）。
$DoneMarker = 'C:\Users\Public\first-logon-done.txt'
# 授權服務裡代表 Windows 的應用程式識別碼（固定值）。
$WindowsLicenseAppId = '55c92734-d682-4d71-983e-d6ec3f16059f'
# 授權狀態 1 表示已啟用。
$LicensedStatus = 1
$ActivationWaitSeconds = 180
$AnswerIsoName = 'answer.iso'

if (-not $CredentialPath) { $CredentialPath = Join-Path $Root 'guest-credential.xml' }
$logDir = Join-Path $Root 'logs'
$logPath = Join-Path $logDir 'vm-setup.log'
$shotDir = Join-Path $logDir 'shots'
$vmDir = Join-Path $Root 'vm'
$diskPath = Join-Path $vmDir "$VMName.vhdx"
$answerIso = Join-Path $Root $AnswerIsoName
$answerTmp = Join-Path $Root 'answer-tmp'
$templatePath = Join-Path $PSScriptRoot 'autounattend.template.xml'

function Write-Log {
    param([string]$Message)
    $line = '{0} {1}' -f (Get-Date -Format 'yyyy-MM-dd HH:mm:ss'), $Message
    Add-Content -LiteralPath $logPath -Value $line -Encoding utf8
    $line
}

function New-IsoFromFolder {
    <# 把一個資料夾做成 ISO（用 Windows 內建的 IMAPI2，不需要另外安裝工具）。 #>
    param([string]$Folder, [string]$Path, [string]$VolumeName)
    if (-not ('IsoWriter' -as [type])) {
        Add-Type -TypeDefinition @'
using System;
using System.IO;
using System.Runtime.InteropServices;
using System.Runtime.InteropServices.ComTypes;
public static class IsoWriter {
    public static void Write(object stream, string path, int blockSize, int totalBlocks) {
        IStream source = (IStream)stream;
        using (FileStream target = File.Create(path)) {
            byte[] buffer = new byte[blockSize];
            IntPtr read = Marshal.AllocHGlobal(sizeof(int));
            try {
                for (int i = 0; i < totalBlocks; i++) {
                    source.Read(buffer, blockSize, read);
                    target.Write(buffer, 0, Marshal.ReadInt32(read));
                }
            } finally { Marshal.FreeHGlobal(read); }
        }
    }
}
'@
    }
    $image = New-Object -ComObject IMAPI2FS.MsftFileSystemImage
    # 1 = ISO9660、2 = Joliet、4 = UDF；三種都做，安裝程式才一定讀得到。
    $image.FileSystemsToCreate = 7
    $image.VolumeName = $VolumeName
    $image.Root.AddTree($Folder, $false)
    $result = $image.CreateResultImage()
    [IsoWriter]::Write($result.ImageStream, $Path, $result.BlockSize, $result.TotalBlocks)
}

function Remove-AnswerFiles {
    <# 把含有明文密碼的東西清掉：暫存資料夾與答案 ISO。 #>
    if (Test-Path -LiteralPath $answerTmp) { Remove-Item -LiteralPath $answerTmp -Recurse -Force }
    if (Test-Path -LiteralPath $answerIso) {
        $attached = @(Get-VMDvdDrive -VMName $VMName -ErrorAction SilentlyContinue | Where-Object Path -eq $answerIso)
        foreach ($drive in $attached) { Remove-VMDvdDrive -VMDvdDrive $drive }
        Remove-Item -LiteralPath $answerIso -Force
    }
}

# ---- 1. 前提 ----
if (-not (Test-Path -LiteralPath $logDir)) { New-Item -ItemType Directory -Path $logDir | Out-Null }
if (-not (Test-Path -LiteralPath $shotDir)) { New-Item -ItemType Directory -Path $shotDir | Out-Null }
Write-Log "開始：虛擬機 $VMName，資料夾 $Root"

try {
    $existing = @(Get-VM -ErrorAction Stop | Where-Object Name -eq $VMName)
} catch {
    Write-Log "沒有 Hyper-V 的管理權限：$($_.Exception.Message)"
    throw '這個帳號還不能管理 Hyper-V。加進 Hyper-V Administrators 群組之後要重新登入才生效。'
}
if ($existing.Count -gt 0) {
    Write-Log "同名的虛擬機已經存在，停下"
    throw "虛擬機 $VMName 已經存在。這支腳本不會覆蓋它；要重建請先自己移除。"
}
if (Test-Path -LiteralPath $diskPath) {
    Write-Log "磁碟檔已經存在，停下：$diskPath"
    throw "磁碟檔已經存在：$diskPath。這支腳本不會覆蓋它。"
}
# 上一次執行如果被中斷，可能留下含明文密碼的檔案：先清掉。
if ((Test-Path -LiteralPath $answerTmp) -or (Test-Path -LiteralPath $answerIso)) {
    Write-Log '發現上一次留下的答案檔，先刪除'
    Remove-AnswerFiles
}
if (-not $IsoPath) {
    $candidates = @(Get-ChildItem -LiteralPath $Root -Filter *.iso -File | Where-Object Name -ne $AnswerIsoName)
    if ($candidates.Count -ne 1) { throw "在 $Root 找到 $($candidates.Count) 個 ISO，請用 -IsoPath 指定要用哪一個。" }
    $IsoPath = $candidates[0].FullName
}
if (-not (Test-Path -LiteralPath $IsoPath)) { throw "找不到安裝用的 ISO：$IsoPath" }
if (-not (Test-Path -LiteralPath $CredentialPath)) { throw "找不到帳號密碼檔：$CredentialPath。先執行 Set-GuestCredential.ps1。" }
if (-not (Test-Path -LiteralPath $templatePath)) { throw "找不到答案檔範本：$templatePath" }
$credential = Import-Clixml -LiteralPath $CredentialPath
if ($credential.Password.Length -eq 0) { throw '帳號密碼檔裡的密碼是空的。' }
$freeBytes = (Get-CimInstance Win32_OperatingSystem).FreePhysicalMemory * 1KB
if ($freeBytes -lt $MemoryStartupBytes + $HostMemoryMarginBytes) {
    Write-Log ("可用記憶體不夠：{0:N1} GB" -f ($freeBytes / 1GB))
    throw ("可用記憶體只有 {0:N1} GB，虛擬機開機要 {1:N0} GB，還要留 {2:N0} GB 給主機。" -f ($freeBytes / 1GB), ($MemoryStartupBytes / 1GB), ($HostMemoryMarginBytes / 1GB))
}
Write-Log "前提都符合。安裝 ISO：$IsoPath；測試帳號：$($credential.UserName)"

Import-Module (Join-Path $PSScriptRoot 'VmInput.psm1') -Force
Set-VmInputLog -Path (Join-Path $logDir 'input.log')

$succeeded = $false
try {
    # ---- 2. 答案 ISO ----
    New-Item -ItemType Directory -Path $answerTmp | Out-Null
    $escape = { param($value) [System.Security.SecurityElement]::Escape($value) }
    $answer = (Get-Content -LiteralPath $templatePath -Raw -Encoding utf8).
        Replace('@@COMPUTERNAME@@', (& $escape $ComputerName)).
        Replace('@@USERNAME@@', (& $escape $credential.UserName)).
        Replace('@@PASSWORD@@', (& $escape $credential.GetNetworkCredential().Password))
    Set-Content -LiteralPath (Join-Path $answerTmp 'autounattend.xml') -Value $answer -Encoding utf8
    $answer = $null
    New-IsoFromFolder -Folder $answerTmp -Path $answerIso -VolumeName 'UNATTEND'
    Remove-Item -LiteralPath $answerTmp -Recurse -Force
    Write-Log '答案 ISO 做好了，暫存資料夾已刪除'

    # ---- 3. 建立虛擬機 ----
    if (-not (Test-Path -LiteralPath $vmDir)) { New-Item -ItemType Directory -Path $vmDir | Out-Null }
    New-VM -Name $VMName -Generation 2 -MemoryStartupBytes $MemoryStartupBytes -Path $vmDir -NewVHDPath $diskPath -NewVHDSizeBytes $DiskSizeBytes | Out-Null
    Set-VM -Name $VMName -ProcessorCount $ProcessorCount -AutomaticCheckpointsEnabled $false -CheckpointType Standard -AutomaticStartAction Nothing -AutomaticStopAction ShutDown
    Set-VMMemory -VMName $VMName -DynamicMemoryEnabled $true -StartupBytes $MemoryStartupBytes -MinimumBytes $MemoryMinimumBytes -MaximumBytes $MemoryMaximumBytes
    # 安裝期間不接網路：有網路的話，第一次開機的設定流程會先下載更新，時間不可控。
    Get-VMNetworkAdapter -VMName $VMName | Disconnect-VMNetworkAdapter
    Add-VMDvdDrive -VMName $VMName -Path $IsoPath
    Add-VMDvdDrive -VMName $VMName -Path $answerIso
    $installDrive = Get-VMDvdDrive -VMName $VMName | Where-Object Path -eq $IsoPath
    Set-VMFirmware -VMName $VMName -FirstBootDevice $installDrive
    try {
        Set-VMKeyProtector -VMName $VMName -NewLocalKeyProtector
        Enable-VMTPM -VMName $VMName
        Write-Log '虛擬 TPM 已啟用'
    } catch {
        Write-Log "虛擬 TPM 開不起來，改靠答案檔略過硬體檢查：$($_.Exception.Message)"
    }
    Write-Log ("虛擬機已建立：{0} 核心，記憶體 {1:N0} 到 {2:N0} GB，磁碟 {3:N0} GB（動態擴充）" -f $ProcessorCount, ($MemoryMinimumBytes / 1GB), ($MemoryMaximumBytes / 1GB), ($DiskSizeBytes / 1GB))

    # ---- 4. 開機並等安裝完成 ----
    Start-VM -Name $VMName
    Write-Log '已開機，開始按鍵讓它從光碟開機'
    Set-VmInputLog -Path ''
    $keyboard = Get-VmDevice -VMName $VMName -Kind Keyboard
    $pressUntil = (Get-Date).AddSeconds($BootKeyPressSeconds)
    while ((Get-Date) -lt $pressUntil) {
        Invoke-CimMethod -InputObject $keyboard -MethodName TypeKey -Arguments @{ KeyCode = [uint32]$BootKeyCode } | Out-Null
        Start-Sleep -Milliseconds $BootKeyIntervalMs
    }
    Set-VmInputLog -Path (Join-Path $logDir 'input.log')
    Write-Log '按鍵結束，等安裝完成'

    $deadline = (Get-Date).AddMinutes($InstallTimeoutMinutes)
    $polls = 0
    $lastState = ''
    while ($true) {
        if ((Get-Date) -gt $deadline) {
            Write-Log "等了 $InstallTimeoutMinutes 分鐘還沒完成，停下（虛擬機留著，方便查原因）"
            throw "安裝逾時（$InstallTimeoutMinutes 分鐘）。看 $shotDir 的截圖判斷卡在哪裡。"
        }
        Start-Sleep -Seconds $PollSeconds
        $polls++
        $state = try {
            $done = Invoke-Command -VMName $VMName -Credential $credential -ErrorAction Stop -ScriptBlock { param($path) Test-Path -LiteralPath $path } -ArgumentList $DoneMarker
            if ($done) { '完成' } else { '已可登入，第一次登入的設定還沒做完' }
        } catch {
            '還連不進去（安裝中或重新開機中）'
        }
        if ($state -ne $lastState) {
            Write-Log "狀態：$state"
            $lastState = $state
        }
        if ($polls % $ScreenshotEveryPolls -eq 0) {
            $shot = Join-Path $shotDir ('install-{0}.png' -f (Get-Date -Format 'HHmmss'))
            try { Save-VmScreenshot -VMName $VMName -Path $shot -Width 1024 -Height 768 } catch { Write-Log "截圖失敗：$($_.Exception.Message)" }
        }
        if ($state -eq '完成') { break }
    }
    $succeeded = $true
} finally {
    # ---- 5. 清掉含明文密碼的檔案 ----
    try {
        Remove-AnswerFiles
        Write-Log '答案 ISO 與暫存資料夾已刪除'
    } catch {
        Write-Log "答案檔沒有刪乾淨，要手動刪除 $answerIso 與 $answerTmp：$($_.Exception.Message)"
    }
}

if ($succeeded) {
    Get-VMDvdDrive -VMName $VMName | Where-Object Path -eq $IsoPath | Remove-VMDvdDrive
    $info = Invoke-Command -VMName $VMName -Credential $credential -ScriptBlock {
        $os = Get-CimInstance Win32_OperatingSystem
        '{0} {1}，電腦名稱 {2}，登入的帳號 {3}' -f $os.Caption, $os.Version, $env:COMPUTERNAME, ((Get-CimInstance Win32_ComputerSystem).UserName)
    }
    Write-Log "安裝完成：$info"

    # ---- 6. 啟用評估版 ----
    if (-not $SkipActivation) {
        Write-Log "暫時接上 $ActivationSwitch，讓評估版向微軟啟用"
        Get-VMNetworkAdapter -VMName $VMName | Connect-VMNetworkAdapter -SwitchName $ActivationSwitch
        try {
            # 接上網路之後系統會自己啟用；這時再手動下啟用指令會撞在一起（0xC004E028），所以只等、不催。
            $license = Invoke-Command -VMName $VMName -Credential $credential -ScriptBlock {
                param($appId, $licensed, $seconds)
                $filter = "PartialProductKey IS NOT NULL AND ApplicationID='$appId'"
                $deadline = (Get-Date).AddSeconds($seconds)
                do {
                    Start-Sleep -Seconds 10
                    $product = Get-CimInstance SoftwareLicensingProduct -Filter $filter | Select-Object -First 1
                } while ($product.LicenseStatus -ne $licensed -and (Get-Date) -lt $deadline)
                [pscustomobject]@{ Status = [int]$product.LicenseStatus; MinutesLeft = [int]$product.GracePeriodRemaining }
            } -ArgumentList $WindowsLicenseAppId, $LicensedStatus, $ActivationWaitSeconds
            if ($license.Status -eq $LicensedStatus) {
                Write-Log ("評估版已啟用，剩餘 {0:N0} 天" -f ($license.MinutesLeft / 1440))
            } else {
                Write-Log "評估版還沒啟用（狀態 $($license.Status)）。沒有啟用的評估版可能會自己關機，要再接上網路處理。"
            }
        } finally {
            Get-VMNetworkAdapter -VMName $VMName | Disconnect-VMNetworkAdapter
            Write-Log '已把虛擬機的網路卡拔掉（預設不接網路）'
        }
    }
}
