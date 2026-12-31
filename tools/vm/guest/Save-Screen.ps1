<#
.SYNOPSIS
在虛擬機裡執行：把畫面擷取成全彩的 PNG，並記下 ForgotShift 各個視窗當時的位置。

.DESCRIPTION
用來做 README 的截圖與示範動畫。主機經由 Hyper-V 擷取到的畫面只有 16 位元色，漸層會出現色階，
所以要全彩的圖時改在虛擬機裡擷取。

- 可以連拍（Count、IntervalMs）。先全部拍在記憶體裡，拍完才存檔，間隔才不會被存檔拖慢。
- 給 Width 與 Height 就只拍那一塊，不給就拍整個主要螢幕。座標都是實際像素，不受縮放比例影響。
- 每一張旁邊有同名的 .json：這一張在螢幕上的位置、拍的時間（從第一張起算的毫秒），
  以及當時 ForgotShift 看得見的視窗（類別名稱與位置）。主機用它來裁切。
- 全部存好之後寫出 <Name>.done，主機靠它知道可以來拿了。
- 只擷取畫面，不讀視窗裡的文字，也不送任何按鍵。

要在登入的桌面工作階段裡執行，而且不能搶走焦點（用 conhost 的 headless 模式啟動）。
虛擬機裡只有 Windows PowerShell 5.1：這個檔案要存成有 BOM 的 UTF-8。
#>
param(
    [string]$OutDir = 'C:\ForgotShift\work\shots',
    [string]$Name = 'shot',
    [int]$Count = 1,
    [int]$IntervalMs = 100,
    # 開始之前先等多久，留時間讓主機那邊準備好送鍵。
    [int]$DelayMs = 0,
    [int]$X = 0,
    [int]$Y = 0,
    [int]$Width = 0,
    [int]$Height = 0
)
$ErrorActionPreference = 'Stop'

Add-Type -TypeDefinition @'
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Text;

public static class ScreenShot {
    delegate bool EnumProc(IntPtr hwnd, IntPtr lparam);
    [StructLayout(LayoutKind.Sequential)]
    struct RECT { public int Left, Top, Right, Bottom; }

    [DllImport("user32.dll")] static extern bool SetProcessDpiAwarenessContext(IntPtr context);
    [DllImport("user32.dll")] static extern bool SetProcessDPIAware();
    [DllImport("user32.dll")] static extern int GetSystemMetrics(int index);
    [DllImport("user32.dll")] static extern bool EnumWindows(EnumProc proc, IntPtr lparam);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr hwnd);
    [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr hwnd, out RECT rect);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr hwnd, out uint process);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetClassNameW(IntPtr hwnd, StringBuilder text, int max);
    [DllImport("dwmapi.dll")] static extern int DwmGetWindowAttribute(IntPtr hwnd, int attribute, out RECT value, int size);
    [DllImport("user32.dll")] static extern IntPtr GetDC(IntPtr hwnd);
    [DllImport("user32.dll")] static extern int ReleaseDC(IntPtr hwnd, IntPtr dc);
    [DllImport("gdi32.dll", SetLastError = true)] static extern bool BitBlt(IntPtr target, int x, int y, int width, int height, IntPtr source, int sourceX, int sourceY, uint operation);

    // SRCCOPY 與 CAPTUREBLT（wingdi.h）。後者把分層視窗也拍進來：提示框是分層視窗，不加就拍不到。
    // System.Drawing 的 CopyFromScreen 不接受這兩個一起用，所以直接呼叫 BitBlt。
    const uint SourceCopy = 0x00CC0020;
    const uint CaptureLayered = 0x40000000;

    // 把螢幕上的一塊畫到 target 上。
    public static void Capture(IntPtr target, int x, int y, int width, int height) {
        IntPtr screen = GetDC(IntPtr.Zero);
        try {
            if (!BitBlt(target, 0, 0, width, height, screen, x, y, SourceCopy | CaptureLayered)) {
                throw new System.ComponentModel.Win32Exception();
            }
        } finally {
            ReleaseDC(IntPtr.Zero, screen);
        }
    }

    // DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2（winuser.h）。
    static readonly IntPtr PerMonitorV2 = new IntPtr(-4);
    // DWMWA_EXTENDED_FRAME_BOUNDS（dwmapi.h）：視窗看得見的外框，不含陰影。
    const int ExtendedFrameBounds = 9;
    // SM_CXSCREEN、SM_CYSCREEN（winuser.h）：主要螢幕的寬與高。
    const int ScreenWidthIndex = 0;
    const int ScreenHeightIndex = 1;

    // 讓這個程序用實際像素看螢幕。不做的話，150% 的螢幕會被當成比較小的螢幕，擷取到的是縮過的圖。
    public static void UsePhysicalPixels() {
        if (!SetProcessDpiAwarenessContext(PerMonitorV2)) { SetProcessDPIAware(); }
    }

    public static int ScreenWidth() { return GetSystemMetrics(ScreenWidthIndex); }
    public static int ScreenHeight() { return GetSystemMetrics(ScreenHeightIndex); }

    // 指定程序目前看得見的視窗，每個一筆「類別名稱|左|上|寬|高」。
    public static string[] Windows(uint[] processes) {
        List<string> found = new List<string>();
        EnumWindows(delegate(IntPtr hwnd, IntPtr lparam) {
            uint process;
            GetWindowThreadProcessId(hwnd, out process);
            if (Array.IndexOf(processes, process) < 0 || !IsWindowVisible(hwnd)) { return true; }
            RECT rect;
            if (DwmGetWindowAttribute(hwnd, ExtendedFrameBounds, out rect, Marshal.SizeOf(typeof(RECT))) != 0) {
                if (!GetWindowRect(hwnd, out rect)) { return true; }
            }
            if (rect.Right <= rect.Left || rect.Bottom <= rect.Top) { return true; }
            StringBuilder name = new StringBuilder(64);
            GetClassNameW(hwnd, name, name.Capacity);
            found.Add(name + "|" + rect.Left + "|" + rect.Top + "|" + (rect.Right - rect.Left) + "|" + (rect.Bottom - rect.Top));
            return true;
        }, IntPtr.Zero);
        return found.ToArray();
    }
}
'@

# 要在用到任何繪圖功能之前做。
[ScreenShot]::UsePhysicalPixels()
Add-Type -AssemblyName System.Drawing

if ($Count -lt 1) { throw 'Count 至少要 1。' }
$screenWidth = [ScreenShot]::ScreenWidth()
$screenHeight = [ScreenShot]::ScreenHeight()
if ($Width -le 0 -or $Height -le 0) { $X = 0; $Y = 0; $Width = $screenWidth; $Height = $screenHeight }
if ($X -lt 0 -or $Y -lt 0 -or $X + $Width -gt $screenWidth -or $Y + $Height -gt $screenHeight) {
    throw "要拍的範圍（$X,$Y 起 ${Width}x$Height）超出螢幕（${screenWidth}x$screenHeight）。"
}
if (-not (Test-Path -LiteralPath $OutDir)) { New-Item -ItemType Directory -Path $OutDir | Out-Null }

$processes = [uint32[]]@(Get-Process -Name ForgotShift -ErrorAction SilentlyContinue | ForEach-Object { $_.Id })

if ($DelayMs -gt 0) { Start-Sleep -Milliseconds $DelayMs }
$frames = New-Object System.Collections.ArrayList
$clock = [System.Diagnostics.Stopwatch]::StartNew()
for ($index = 0; $index -lt $Count; $index++) {
    $due = [int64]$index * $IntervalMs
    $wait = $due - $clock.ElapsedMilliseconds
    if ($wait -gt 0) { Start-Sleep -Milliseconds $wait }
    $bitmap = New-Object System.Drawing.Bitmap($Width, $Height, [System.Drawing.Imaging.PixelFormat]::Format24bppRgb)
    $graphics = [System.Drawing.Graphics]::FromImage($bitmap)
    $at = $clock.ElapsedMilliseconds
    $target = $graphics.GetHdc()
    try {
        [ScreenShot]::Capture($target, $X, $Y, $Width, $Height)
    } finally {
        $graphics.ReleaseHdc($target)
        $graphics.Dispose()
    }
    [void]$frames.Add(@{ Bitmap = $bitmap; At = $at; Windows = [ScreenShot]::Windows($processes) })
}

$encoding = New-Object System.Text.UTF8Encoding($false)
for ($index = 0; $index -lt $frames.Count; $index++) {
    $frame = $frames[$index]
    $base = if ($Count -eq 1) { $Name } else { '{0}-{1:D3}' -f $Name, $index }
    $frame.Bitmap.Save((Join-Path $OutDir "$base.png"), [System.Drawing.Imaging.ImageFormat]::Png)
    $frame.Bitmap.Dispose()
    $windows = @($frame.Windows | ForEach-Object {
            $part = $_ -split '\|'
            @{ class = $part[0]; x = [int]$part[1]; y = [int]$part[2]; width = [int]$part[3]; height = [int]$part[4] }
        })
    $info = @{
        x = $X; y = $Y; width = $Width; height = $Height
        screenWidth = $screenWidth; screenHeight = $screenHeight
        atMs = $frame.At
        windows = $windows
    }
    [System.IO.File]::WriteAllText((Join-Path $OutDir "$base.json"), ($info | ConvertTo-Json -Depth 4), $encoding)
}
[System.IO.File]::WriteAllText((Join-Path $OutDir "$Name.done"), "$($frames.Count)", $encoding)
