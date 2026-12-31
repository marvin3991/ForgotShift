<#
.SYNOPSIS
在虛擬機裡執行：記下提示框出現與消失時，畫面上的顏色是怎麼變的。

.DESCRIPTION
每隔幾毫秒讀一次螢幕上一個點的顏色。那個點在提示框左邊框線的內側、文字的左邊，只有底色。
顏色或「視窗有沒有顯示」和上一次不同時記一行：
  開始後第幾毫秒、視窗有沒有顯示（1 或 0）、紅 綠 藍、讀的是哪一點（左,上）。
提示框直接跳出來的話，顏色會從背景一步變成底色；淡入的話中間會有好幾個過渡的顏色。
只讀一個點的顏色，不讀視窗裡的文字，也不送任何按鍵。

要在登入的桌面工作階段裡執行（用互動式的排程工作啟動），否則讀不到桌面上的畫面。
開始時記一行 start，結束時記一行 done。虛擬機裡只有 Windows PowerShell 5.1，所以這支腳本不用 7 的語法。

這個檔案要存成有 BOM 的 UTF-8，原因見 Watch-Overlay.ps1 的說明。
#>
param(
    [string]$LogPath = 'C:\ForgotShift\work\fade.log',
    # 記錄多久。
    [int]$Seconds = 30
)
$ErrorActionPreference = 'Stop'

Add-Type -TypeDefinition @'
using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;

public static class FadeTrace {
    delegate bool EnumProc(IntPtr hwnd, IntPtr lparam);
    [StructLayout(LayoutKind.Sequential)]
    struct RECT { public int Left, Top, Right, Bottom; }

    [DllImport("user32.dll")] static extern bool SetProcessDPIAware();
    [DllImport("user32.dll")] static extern bool EnumWindows(EnumProc proc, IntPtr lparam);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr hwnd);
    [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr hwnd, out RECT rect);
    [DllImport("user32.dll")] static extern uint GetDpiForWindow(IntPtr hwnd);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetClassNameW(IntPtr hwnd, StringBuilder text, int max);
    [DllImport("user32.dll")] static extern IntPtr GetDC(IntPtr hwnd);
    [DllImport("user32.dll")] static extern int ReleaseDC(IntPtr hwnd, IntPtr dc);
    [DllImport("gdi32.dll")] static extern IntPtr CreateCompatibleDC(IntPtr dc);
    [DllImport("gdi32.dll")] static extern IntPtr CreateCompatibleBitmap(IntPtr dc, int width, int height);
    [DllImport("gdi32.dll")] static extern IntPtr SelectObject(IntPtr dc, IntPtr item);
    [DllImport("gdi32.dll")] static extern bool BitBlt(IntPtr target, int x, int y, int width, int height, IntPtr source, int sourceX, int sourceY, uint operation);
    [DllImport("gdi32.dll")] static extern uint GetPixel(IntPtr dc, int x, int y);
    [DllImport("gdi32.dll")] static extern bool DeleteObject(IntPtr item);
    [DllImport("gdi32.dll")] static extern bool DeleteDC(IntPtr dc);

    // 複製畫面，並包含分層視窗（提示框就是分層視窗）。
    const uint SRCCOPY = 0x00CC0020;
    const uint CAPTUREBLT = 0x40000000;
    // 100% 縮放時的螢幕解析度（Windows 的定義）。
    const double BaseDpi = 96.0;

    // 類別名稱符合的視窗，隱藏中的也算。找不到是 IntPtr.Zero。
    static IntPtr Find(string className) {
        IntPtr found = IntPtr.Zero;
        EnumWindows(delegate(IntPtr hwnd, IntPtr lparam) {
            StringBuilder name = new StringBuilder(64);
            GetClassNameW(hwnd, name, name.Capacity);
            if (name.ToString() == className) { found = hwnd; return false; }
            return true;
        }, IntPtr.Zero);
        return found;
    }

    // insetLogical：要讀的點離視窗左緣幾個像素（100% 縮放時的數值，會照視窗的縮放比例放大）。
    public static string[] Run(string className, int seconds, int insetLogical) {
        List<string> lines = new List<string>();
        // 之後取得的座標才會是實際的像素，不是被系統縮放過的。
        SetProcessDPIAware();
        IntPtr hwnd = Find(className);
        if (hwnd == IntPtr.Zero) { lines.Add("no-window"); return lines.ToArray(); }

        IntPtr screen = GetDC(IntPtr.Zero);
        IntPtr memory = CreateCompatibleDC(screen);
        IntPtr bitmap = CreateCompatibleBitmap(screen, 1, 1);
        IntPtr previous = SelectObject(memory, bitmap);
        Stopwatch watch = Stopwatch.StartNew();
        int x = -1, y = -1, samples = 0;
        string last = "";
        while (watch.ElapsedMilliseconds < seconds * 1000L) {
            bool visible = IsWindowVisible(hwnd);
            RECT rect;
            if (visible && GetWindowRect(hwnd, out rect) && rect.Right > rect.Left && rect.Bottom > rect.Top) {
                x = rect.Left + (int)Math.Round(insetLogical * GetDpiForWindow(hwnd) / BaseDpi);
                y = (rect.Top + rect.Bottom) / 2;
            }
            // 提示框還沒出現過就不知道要讀哪一點。
            if (x >= 0) {
                long at = watch.ElapsedMilliseconds;
                BitBlt(memory, 0, 0, 1, 1, screen, x, y, SRCCOPY | CAPTUREBLT);
                uint color = GetPixel(memory, 0, 0);
                string now = (visible ? "1" : "0") + " " + (color & 0xFF) + " " + ((color >> 8) & 0xFF) + " " + ((color >> 16) & 0xFF) + " " + x + "," + y;
                if (now != last) { lines.Add(at + " " + now); last = now; }
                samples++;
            }
            Thread.Sleep(1);
        }
        lines.Add("samples " + samples + " " + watch.ElapsedMilliseconds);
        SelectObject(memory, previous);
        DeleteObject(bitmap);
        DeleteDC(memory);
        ReleaseDC(IntPtr.Zero, screen);
        return lines.ToArray();
    }
}
'@

# 視窗四周留給微光的 12 個像素，再往內 8 個像素：在框線（2.5 像素）內側、文字（再往內 18 像素才開始）的左邊。
# 這幾個數值來自 crates/overlay/src/design.rs 的 GLOW_MARGIN、BORDER_WIDTH、PADDING_X。
$InsetLogical = 20
$encoding = New-Object System.Text.UTF8Encoding($false)
[System.IO.File]::WriteAllText($LogPath, "start`r`n", $encoding)
$lines = [FadeTrace]::Run('ForgotShiftOverlay', $Seconds, $InsetLogical)
[System.IO.File]::AppendAllText($LogPath, (($lines + 'done') -join "`r`n") + "`r`n", $encoding)
