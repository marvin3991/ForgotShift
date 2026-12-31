<#
.SYNOPSIS
從主機操作測試用虛擬機裡的 Windows：連線、在登入的桌面上啟動程式、讀回檔案。

.DESCRIPTION
用的是 PowerShell Direct（Invoke-Command -VMName），不經過網路。執行的帳號要在 Hyper-V Administrators 群組，
虛擬機裡的帳號密碼由 Set-GuestCredential.ps1 產生的檔案提供，這個模組不顯示也不記錄密碼。

PowerShell Direct 的工作階段不在登入的桌面上：直接在裡面啟動的視窗程式，桌面上看不到。
要讓程式出現在桌面上（ForgotShift、記事本、觀察提示框的腳本），用 Start-GuestProgram，
它會建立一個互動式的排程工作來啟動，啟動後就把工作刪掉。
#>

Set-StrictMode -Version Latest

function Get-GuestCredential {
    <# 讀取虛擬機測試帳號的帳號密碼檔。 #>
    param([string]$Path = 'D:\ForgotShift-VM\guest-credential.xml')
    if (-not (Test-Path -LiteralPath $Path)) { throw "找不到帳號密碼檔：$Path。先執行 Set-GuestCredential.ps1。" }
    Import-Clixml -LiteralPath $Path
}

function New-GuestSession {
    <# 連到虛擬機。用完要 Remove-PSSession。 #>
    param(
        [string]$VMName = 'ForgotShiftTest',
        [pscredential]$Credential = (Get-GuestCredential)
    )
    New-PSSession -VMName $VMName -Credential $Credential
}

function Start-GuestProgram {
    <#
    .SYNOPSIS
    在虛擬機登入的桌面上啟動一個程式（不提高權限，和使用者自己點兩下相同）。

    .DESCRIPTION
    Hidden 用在不需要視窗的 PowerShell 腳本：經由 conhost 的 headless 模式啟動，桌面上不會出現視窗，也不會搶走焦點。
    #>
    param(
        [Parameter(Mandatory)][System.Management.Automation.Runspaces.PSSession]$Session,
        [Parameter(Mandatory)][string]$FilePath,
        [string]$Arguments = '',
        [switch]$Hidden
    )
    Invoke-Command -Session $Session -ScriptBlock {
        param($filePath, $arguments, $hidden)
        $execute = $filePath
        $argumentText = $arguments
        if ($hidden) {
            $execute = "$env:WINDIR\System32\conhost.exe"
            $argumentText = ('--headless "{0}" {1}' -f $filePath, $arguments).Trim()
        }
        $user = (Get-CimInstance Win32_ComputerSystem).UserName
        if (-not $user) { throw '虛擬機裡沒有人登入桌面，互動式的工作啟動不了。' }
        $name = 'fs-' + [guid]::NewGuid().ToString('N').Substring(0, 8)
        $action = if ($argumentText) {
            New-ScheduledTaskAction -Execute $execute -Argument $argumentText
        } else {
            New-ScheduledTaskAction -Execute $execute
        }
        $principal = New-ScheduledTaskPrincipal -UserId $user -LogonType Interactive -RunLevel Limited
        $settings = New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -ExecutionTimeLimit ([TimeSpan]::Zero)
        Register-ScheduledTask -TaskName $name -Action $action -Principal $principal -Settings $settings | Out-Null
        try {
            Start-ScheduledTask -TaskName $name
            # 等工作真的把程式叫起來再刪，否則有時候來不及啟動。
            $deadline = (Get-Date).AddSeconds(10)
            do {
                Start-Sleep -Milliseconds 200
                $info = Get-ScheduledTaskInfo -TaskName $name
            } while ($info.LastRunTime -lt (Get-Date).AddMinutes(-1) -and (Get-Date) -lt $deadline)
        } finally {
            Unregister-ScheduledTask -TaskName $name -Confirm:$false
        }
    } -ArgumentList $FilePath, $Arguments, [bool]$Hidden
}

function Get-GuestText {
    <# 讀回虛擬機裡一個文字檔的內容（預設 UTF-8）。檔案不存在時回傳 $null。 #>
    param(
        [Parameter(Mandatory)][System.Management.Automation.Runspaces.PSSession]$Session,
        [Parameter(Mandatory)][string]$Path,
        [ValidateSet('UTF8', 'Unicode', 'Default')][string]$Encoding = 'UTF8'
    )
    Invoke-Command -Session $Session -ScriptBlock {
        param($path, $encoding)
        if (-not (Test-Path -LiteralPath $path)) { return $null }
        Get-Content -LiteralPath $path -Raw -Encoding $encoding
    } -ArgumentList $Path, $Encoding
}

Export-ModuleMember -Function Get-GuestCredential, New-GuestSession, Start-GuestProgram, Get-GuestText
