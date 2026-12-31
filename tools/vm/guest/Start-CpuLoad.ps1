<#
.SYNOPSIS
在虛擬機裡執行：讓一顆處理器核心忙碌指定的秒數，用來模擬剛開機、系統還很忙的情況。

.DESCRIPTION
只做沒有用處的計算，不讀寫檔案，也不碰其他程式。要讓幾顆核心忙碌就同時啟動幾個。
Seconds 到了自己結束。

虛擬機裡只有 Windows PowerShell 5.1：這個檔案要存成有 BOM 的 UTF-8。
#>
param(
    [int]$Seconds = 120
)
$deadline = (Get-Date).AddSeconds($Seconds)
$value = 0.0
while ((Get-Date) -lt $deadline) {
    # 每看一次時間之間做一小批計算，才不會把時間都花在讀時鐘上。
    for ($i = 0; $i -lt 20000; $i++) { $value = [math]::Sqrt($value + $i) }
}
