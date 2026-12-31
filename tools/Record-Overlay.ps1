<#
.SYNOPSIS
在這台電腦記下 ForgotShift 的提示框什麼時候出現、什麼時候消失，以及當時的位置、大小與所在螢幕的縮放比例。

.DESCRIPTION
真人實測時用，例如把視窗拖到縮放比例不同的螢幕、或從休眠喚醒之後，事後可以對照時間與大小。

- 每隔 IntervalMs 毫秒看一次類別名稱是 ForgotShiftOverlay 的視窗有沒有顯示，狀態有變就在記錄檔加一行：
  時間、shown 或 hidden；shown 後面是「左,上,寬,高」（實際像素）與那個螢幕的縮放比例。
- 只看視窗有沒有顯示和它的外框，不讀視窗裡的文字，也不送任何按鍵。
- StopFile 出現時結束；最久執行 MaxMinutes 分鐘，免得忘記關。

虛擬機裡用的是 tools\vm\guest\Watch-Overlay.ps1。那一支沒有宣告支援高 DPI，在縮放比例不同的螢幕上讀到的大小不是實際像素，所以另外寫這一支。

.EXAMPLE
pwsh -NoProfile -File tools\Record-Overlay.ps1 -LogPath local\overlay-host.log -StopFile local\overlay-host.stop
#>
param(
    [Parameter(Mandatory)][string]$LogPath,
    [Parameter(Mandatory)][string]$StopFile,
    [int]$IntervalMs = 40,
    [int]$MaxMinutes = 240
)
chcp 65001 > $null
[Console]::OutputEncoding = [System.Text.Encoding]::UTF8
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

Add-Type -TypeDefinition @'
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Text;

public static class OverlayRecord {
    delegate bool EnumProc(IntPtr hwnd, IntPtr lparam);
    [StructLayout(LayoutKind.Sequential)]
    struct RECT { public int Left, Top, Right, Bottom; }

    [DllImport("user32.dll")] static extern bool SetProcessDpiAwarenessContext(IntPtr context);
    [DllImport("user32.dll")] static extern bool EnumWindows(EnumProc proc, IntPtr lparam);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr hwnd);
    [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr hwnd, out RECT rect);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetClassNameW(IntPtr hwnd, StringBuilder text, int max);
    [DllImport("user32.dll")] static extern IntPtr MonitorFromWindow(IntPtr hwnd, uint flags);
    [DllImport("shcore.dll")] static extern int GetDpiForMonitor(IntPtr monitor, int type, out uint x, out uint y);

    // DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2（winuser.h）。
    static readonly IntPtr PerMonitorV2 = new IntPtr(-4);
    // MONITOR_DEFAULTTONEAREST（winuser.h）。
    const uint NearestMonitor = 2;
    // MDT_EFFECTIVE_DPI（shellscalingapi.h）：使用者在設定裡選的縮放比例換算成的 DPI。
    const int EffectiveDpi = 0;
    // 100% 縮放時的 DPI（USER_DEFAULT_SCREEN_DPI，winuser.h）。
    const uint BaseDpi = 96;

    // 讓這個程序用實際像素看螢幕。不做的話，在縮放過的螢幕上讀到的位置與大小是換算過的。
    public static bool UsePhysicalPixels() { return SetProcessDpiAwarenessContext(PerMonitorV2); }

    // 目前顯示中的提示框，每個一筆「左,上,寬,高 scale=百分比」。沒有顯示就是空的。
    public static string Visible(string className) {
        List<string> found = new List<string>();
        EnumWindows(delegate(IntPtr hwnd, IntPtr lparam) {
            StringBuilder name = new StringBuilder(64);
            GetClassNameW(hwnd, name, name.Capacity);
            if (name.ToString() != className || !IsWindowVisible(hwnd)) { return true; }
            RECT rect;
            if (!GetWindowRect(hwnd, out rect) || rect.Right <= rect.Left || rect.Bottom <= rect.Top) { return true; }
            uint dpiX, dpiY;
            string scale = "?";
            if (GetDpiForMonitor(MonitorFromWindow(hwnd, NearestMonitor), EffectiveDpi, out dpiX, out dpiY) == 0) {
                scale = (dpiX * 100 / BaseDpi).ToString();
            }
            found.Add(rect.Left + "," + rect.Top + "," + (rect.Right - rect.Left) + "," + (rect.Bottom - rect.Top) + " scale=" + scale);
            return true;
        }, IntPtr.Zero);
        return string.Join(" | ", found.ToArray());
    }
}
'@

# 要在讀任何視窗位置之前做。
$physical = [OverlayRecord]::UsePhysicalPixels()

$className = 'ForgotShiftOverlay'
$encoding = New-Object System.Text.UTF8Encoding($false)
$LogPath = [System.IO.Path]::GetFullPath($LogPath)
$StopFile = [System.IO.Path]::GetFullPath($StopFile)
function Add-Line([string]$text) {
    $line = '{0} {1}' -f (Get-Date -Format 'yyyy-MM-ddTHH:mm:ss.fff'), $text
    [System.IO.File]::AppendAllText($LogPath, $line + "`n", $encoding)
}

if (Test-Path -LiteralPath $StopFile) { Remove-Item -LiteralPath $StopFile -Force }
Add-Line "start physical-pixels=$physical"
$deadline = (Get-Date).AddMinutes($MaxMinutes)
$last = ''
while (-not (Test-Path -LiteralPath $StopFile) -and (Get-Date) -lt $deadline) {
    $now = [OverlayRecord]::Visible($className)
    if ($now -ne $last) {
        if ($now) { Add-Line "shown $now" } else { Add-Line 'hidden' }
        $last = $now
    }
    Start-Sleep -Milliseconds $IntervalMs
}
Add-Line 'stop'
