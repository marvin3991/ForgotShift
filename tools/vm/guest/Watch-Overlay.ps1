<#
.SYNOPSIS
在虛擬機裡執行：記下 ForgotShift 的提示框什麼時候出現、什麼時候消失。

.DESCRIPTION
每隔 IntervalMs 毫秒看一次 ForgotShift 程序底下類別名稱是 ForgotShiftOverlay 的視窗有沒有顯示，
狀態有變就在記錄檔加一行：時間、shown 或 hidden、視窗的位置與大小。
只看視窗有沒有顯示，不讀視窗裡的文字，也不送任何按鍵。

要在登入的桌面工作階段裡執行（用互動式的排程工作啟動），否則看不到桌面上的視窗。
StopFile 出現時結束。虛擬機裡只有 Windows PowerShell 5.1，所以這支腳本不用 7 的語法。

這個檔案要存成有 BOM 的 UTF-8。Windows PowerShell 5.1 會把沒有 BOM 的檔案當成 Big5 來讀，
中文註解的最後一個位元組會把換行吃掉，下一行程式就不見了（2026-12-30 實際遇到）。
#>
param(
    [string]$LogPath = 'C:\ForgotShift\work\overlay.log',
    [string]$StopFile = 'C:\ForgotShift\work\overlay.stop',
    [int]$IntervalMs = 40
)
$ErrorActionPreference = 'Stop'

Add-Type -TypeDefinition @'
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Text;

public static class OverlayWatch {
    delegate bool EnumProc(IntPtr hwnd, IntPtr lparam);
    [StructLayout(LayoutKind.Sequential)]
    struct RECT { public int Left, Top, Right, Bottom; }

    [DllImport("user32.dll")] static extern bool EnumWindows(EnumProc proc, IntPtr lparam);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr hwnd);
    [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr hwnd, out RECT rect);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetClassNameW(IntPtr hwnd, StringBuilder text, int max);

    // 目前顯示中的提示框，每個一筆「左,上,寬,高」。沒有顯示就是空的。
    public static string Visible(string className) {
        List<string> found = new List<string>();
        EnumWindows(delegate(IntPtr hwnd, IntPtr lparam) {
            StringBuilder name = new StringBuilder(64);
            GetClassNameW(hwnd, name, name.Capacity);
            if (name.ToString() == className && IsWindowVisible(hwnd)) {
                RECT rect;
                if (GetWindowRect(hwnd, out rect) && rect.Right > rect.Left && rect.Bottom > rect.Top) {
                    found.Add(rect.Left + "," + rect.Top + "," + (rect.Right - rect.Left) + "," + (rect.Bottom - rect.Top));
                }
            }
            return true;
        }, IntPtr.Zero);
        return string.Join(" ", found.ToArray());
    }
}
'@

$className = 'ForgotShiftOverlay'
$encoding = New-Object System.Text.UTF8Encoding($false)
function Add-Line([string]$text) {
    $line = '{0} {1}' -f (Get-Date -Format 'yyyy-MM-ddTHH:mm:ss.fff'), $text
    [System.IO.File]::AppendAllText($LogPath, $line + "`r`n", $encoding)
}

if (Test-Path -LiteralPath $StopFile) { Remove-Item -LiteralPath $StopFile -Force }
Add-Line 'start'
$last = ''
while (-not (Test-Path -LiteralPath $StopFile)) {
    $now = [OverlayWatch]::Visible($className)
    if ($now -ne $last) {
        if ($now) { Add-Line "shown $now" } else { Add-Line 'hidden' }
        $last = $now
    }
    Start-Sleep -Milliseconds $IntervalMs
}
Add-Line 'stop'
