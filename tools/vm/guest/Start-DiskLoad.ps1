<#
.SYNOPSIS
在虛擬機裡執行：持續讀取一個資料夾底下的檔案指定的秒數，用來模擬剛開機、磁碟還很忙的情況。

.DESCRIPTION
只讀取，不寫入、不修改任何檔案，讀到的內容直接丟掉。讀不到的檔案略過。
Seconds 到了自己結束；資料夾讀完一輪還沒到時間就再讀一輪。

虛擬機裡只有 Windows PowerShell 5.1：這個檔案要存成有 BOM 的 UTF-8。
#>
param(
    [string]$Path = 'C:\Windows\System32',
    [int]$Seconds = 300
)
# 一次讀多少位元組。
$ChunkBytes = 1MB

$deadline = (Get-Date).AddSeconds($Seconds)
$buffer = New-Object byte[] $ChunkBytes
while ((Get-Date) -lt $deadline) {
    foreach ($file in (Get-ChildItem -LiteralPath $Path -File -Recurse -ErrorAction SilentlyContinue)) {
        if ((Get-Date) -ge $deadline) { break }
        try {
            $stream = [System.IO.File]::Open($file.FullName, [System.IO.FileMode]::Open, [System.IO.FileAccess]::Read, [System.IO.FileShare]::ReadWrite)
            try {
                while ($stream.Read($buffer, 0, $buffer.Length) -gt 0) { }
            } finally {
                $stream.Dispose()
            }
        } catch {
            # 讀不到（被鎖住或沒有權限）就略過。
        }
    }
}
