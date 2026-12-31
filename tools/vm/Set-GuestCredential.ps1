<#
.SYNOPSIS
替測試用虛擬機的本機帳號設定密碼，加密後存到虛擬機的資料夾。

.DESCRIPTION
密碼由執行的人當場輸入：輸入時不會顯示，也不會寫進 repo、記錄檔或畫面。
存檔用的是 Windows 的資料保護（DPAPI）：只有同一個 Windows 帳號在同一台電腦上解得開。
這支腳本只存帳號與密碼，不建立虛擬機，也不建立帳號；帳號是安裝虛擬機的 Windows 時才建立的。

.EXAMPLE
pwsh -NoProfile -File tools\vm\Set-GuestCredential.ps1
#>
param(
    [string]$UserName = 'fstest',
    [string]$Path = 'D:\ForgotShift-VM\guest-credential.xml'
)
chcp 65001 > $null
[Console]::OutputEncoding = [System.Text.Encoding]::UTF8
$ErrorActionPreference = 'Stop'

if (Test-Path -LiteralPath $Path) {
    throw "已經有一份了：$Path。要重設的話，請先自己刪掉這個檔案再執行。"
}
$folder = Split-Path -Parent $Path
if (-not (Test-Path -LiteralPath $folder)) {
    throw "找不到資料夾：$folder"
}

$message = "替測試用虛擬機的本機帳號 $UserName 設定密碼。不能空白；不要用你在別處使用的密碼。"
$credential = Get-Credential -UserName $UserName -Message $message
if (-not $credential -or $credential.Password.Length -eq 0) {
    throw '沒有輸入密碼，沒有存檔。'
}
if ($credential.UserName -ne $UserName) {
    throw "帳號名稱要維持 $UserName，沒有存檔。"
}
$credential | Export-Clixml -LiteralPath $Path
"已存檔：$Path（帳號 $UserName，密碼已加密，只有這個 Windows 帳號解得開）"
