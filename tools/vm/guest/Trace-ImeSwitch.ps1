<#
.SYNOPSIS
在虛擬機裡執行：記下目前輸入欄位的輸入法模式隨時間的變化，也可以照 ForgotShift 的做法切換一次，診斷用。

.DESCRIPTION
用來查「開機後第一次轉換，輸入法沒有切到中文（E402）」。讀與寫都和 ForgotShift 用同一種方式：
對輸入欄位的預設輸入法視窗送 WM_IME_CONTROL（crates\platform\src\win\ime.rs）。

Plan 是一串用逗號分開的步驟，依序執行，每一步都記下開始的時間（從腳本啟動起算的毫秒）、結果、那一次系統呼叫花了多久：
  read:次數:間隔毫秒   連續讀模式。結果是十六進位的轉換模式；逾時記成 timeout
  set1 / set0          先讀再把「本國文字」位元設成 1 或 0（等於 ime.rs 的 set_native）
  tap                  用 SendInput 單獨按一下左 Shift（等於 inject.rs 的 tap_shift）
  algo                 照 ime.rs 的 switch_mode 切到中文：最多 3 次，每次之後等 30 毫秒，時限 300 毫秒
  back:個數            用 SendInput 逐一送 Backspace，每個之後等 10 毫秒（等於 inject.rs 的 replace_text 刪字的部分）
  text:字碼+字碼       用 SendInput 以 Unicode 方式整批送出文字（等於 replace_text 送字的部分）。
                       字碼是十六進位的 UTF-16，用加號分開，例如 4F60+597D
  sleep:毫秒           只等待

要在登入的桌面工作階段裡執行，而且不能搶走焦點（用 conhost 的 headless 模式啟動）。
它只會讀寫輸入法的模式、送 Shift、送 Backspace 與 Plan 指定的文字，不讀輸入欄位裡的文字。
虛擬機裡只有 Windows PowerShell 5.1：這個檔案要存成有 BOM 的 UTF-8。
#>
param(
    [string]$LogPath = 'C:\ForgotShift\work\ime-trace.log',
    [string]$Plan = 'read:500:10',
    # 開始之前先等多久，留時間讓要觀察的視窗取得焦點。
    [int]$DelayMs = 0
)
$ErrorActionPreference = 'Stop'

Add-Type -TypeDefinition @'
using System;
using System.Diagnostics;
using System.Runtime.InteropServices;
using System.Text;

public static class ImeTrace {
    [StructLayout(LayoutKind.Sequential)]
    struct RECT { public int l, t, r, b; }
    [StructLayout(LayoutKind.Sequential)]
    struct GUITHREADINFO {
        public int cbSize; public int flags;
        public IntPtr hwndActive, hwndFocus, hwndCapture, hwndMenuOwner, hwndMoveSize, hwndCaret;
        public RECT rcCaret;
    }
    [StructLayout(LayoutKind.Sequential)]
    struct KEYBDINPUT { public ushort wVk; public ushort wScan; public uint dwFlags; public uint time; public IntPtr dwExtraInfo; }
    [StructLayout(LayoutKind.Explicit, Size = 40)]
    struct INPUT { [FieldOffset(0)] public uint type; [FieldOffset(8)] public KEYBDINPUT ki; }

    [DllImport("user32.dll")] static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr hwnd, out uint pid);
    [DllImport("user32.dll")] static extern bool GetGUIThreadInfo(uint thread, ref GUITHREADINFO info);
    [DllImport("user32.dll")] static extern IntPtr GetKeyboardLayout(uint thread);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetClassNameW(IntPtr hwnd, StringBuilder text, int max);
    [DllImport("imm32.dll")] static extern IntPtr ImmGetDefaultIMEWnd(IntPtr hwnd);
    [DllImport("user32.dll")] static extern IntPtr SendMessageTimeoutW(IntPtr hwnd, uint msg, IntPtr wparam, IntPtr lparam, uint flags, uint timeout, out IntPtr result);
    [DllImport("user32.dll")] static extern uint SendInput(uint count, INPUT[] inputs, int size);
    [DllImport("user32.dll")] static extern uint MapVirtualKeyW(uint code, uint type);

    // 以下數值和 crates\platform 用的相同。
    const uint WM_IME_CONTROL = 0x0283;
    const int IMC_GETCONVERSIONMODE = 0x0001;
    const int IMC_SETCONVERSIONMODE = 0x0002;
    const uint SMTO_ABORTIFHUNG = 0x0002;
    const uint QUERY_TIMEOUT_MS = 50;
    public const int IME_CMODE_NATIVE = 0x0001;
    const ushort VK_LSHIFT = 0xA0;
    const ushort VK_BACK = 0x08;
    const uint KEYEVENTF_KEYUP = 0x0002;
    const uint KEYEVENTF_UNICODE = 0x0004;

    public static IntPtr Focus = IntPtr.Zero;
    public static IntPtr Ime = IntPtr.Zero;
    public static uint Thread = 0;
    // 最近一次讀、寫或送鍵的系統呼叫花了幾毫秒。在這裡量，才不會把 PowerShell 自己的開銷算進去。
    public static double LastMs = 0;
    static Stopwatch watch = new Stopwatch();

    static string ClassOf(IntPtr hwnd) {
        StringBuilder name = new StringBuilder(128);
        GetClassNameW(hwnd, name, name.Capacity);
        return name.ToString();
    }

    // 找出前景視窗裡有焦點的控制項與它的預設輸入法視窗，回傳一行說明。
    public static string Locate() {
        IntPtr foreground = GetForegroundWindow();
        uint pid;
        Thread = GetWindowThreadProcessId(foreground, out pid);
        GUITHREADINFO info = new GUITHREADINFO();
        info.cbSize = Marshal.SizeOf(typeof(GUITHREADINFO));
        GetGUIThreadInfo(Thread, ref info);
        Focus = info.hwndFocus != IntPtr.Zero ? info.hwndFocus : foreground;
        Ime = ImmGetDefaultIMEWnd(Focus);
        string process = "?";
        try { process = Process.GetProcessById((int)pid).ProcessName; } catch (Exception) { }
        return "process=" + process + " foreground=" + ClassOf(foreground) + " focus=" + ClassOf(Focus)
            + " ime=0x" + Ime.ToInt64().ToString("X") + " layout=0x" + (GetKeyboardLayout(Thread).ToInt64() & 0xFFFFFFFF).ToString("X");
    }

    // 回傳轉換模式；逾時或失敗回傳 -1。
    public static int Read() {
        IntPtr reply;
        watch.Restart();
        IntPtr sent = SendMessageTimeoutW(Ime, WM_IME_CONTROL, (IntPtr)IMC_GETCONVERSIONMODE, IntPtr.Zero, SMTO_ABORTIFHUNG, QUERY_TIMEOUT_MS, out reply);
        LastMs = watch.Elapsed.TotalMilliseconds;
        return sent == IntPtr.Zero ? -1 : (int)reply.ToInt64();
    }

    // 回傳訊息有沒有送到。
    public static bool Write(int mode) {
        IntPtr reply;
        watch.Restart();
        IntPtr sent = SendMessageTimeoutW(Ime, WM_IME_CONTROL, (IntPtr)IMC_SETCONVERSIONMODE, (IntPtr)mode, SMTO_ABORTIFHUNG, QUERY_TIMEOUT_MS, out reply);
        LastMs = watch.Elapsed.TotalMilliseconds;
        return sent != IntPtr.Zero;
    }

    // 一個按鍵的按下與放開，一次交給系統。
    static bool Tap(ushort key) {
        ushort scan = (ushort)MapVirtualKeyW(key, 0);
        INPUT[] inputs = new INPUT[2];
        inputs[0].type = 1; inputs[0].ki.wVk = key; inputs[0].ki.wScan = scan;
        inputs[1].type = 1; inputs[1].ki.wVk = key; inputs[1].ki.wScan = scan; inputs[1].ki.dwFlags = KEYEVENTF_KEYUP;
        watch.Restart();
        bool sent = SendInput(2, inputs, Marshal.SizeOf(typeof(INPUT))) == 2;
        LastMs = watch.Elapsed.TotalMilliseconds;
        return sent;
    }

    public static bool TapShift() { return Tap(VK_LSHIFT); }

    public static bool TapBackspace() { return Tap(VK_BACK); }

    // 以 Unicode 方式整批送出文字：每個 UTF-16 單位一組按下與放開。
    public static bool SendText(string text) {
        INPUT[] inputs = new INPUT[text.Length * 2];
        for (int i = 0; i < text.Length; i++) {
            inputs[2 * i].type = 1; inputs[2 * i].ki.wScan = text[i]; inputs[2 * i].ki.dwFlags = KEYEVENTF_UNICODE;
            inputs[2 * i + 1].type = 1; inputs[2 * i + 1].ki.wScan = text[i]; inputs[2 * i + 1].ki.dwFlags = KEYEVENTF_UNICODE | KEYEVENTF_KEYUP;
        }
        watch.Restart();
        bool sent = SendInput((uint)inputs.Length, inputs, Marshal.SizeOf(typeof(INPUT))) == inputs.Length;
        LastMs = watch.Elapsed.TotalMilliseconds;
        return sent;
    }
}
'@

# 和 crates\platform\src\timing.rs、crates\app\src\win\platform.rs 相同的數值。
$ImeSetAttempts = 3
$ImeSettleMs = 30
$SwitchDeadlineMs = 300
$BackspaceGapMs = 10

$encoding = New-Object System.Text.UTF8Encoding($false)
$clock = [System.Diagnostics.Stopwatch]::StartNew()
$buffer = New-Object System.Collections.Generic.List[string]
function Add-Entry([string]$step, [double]$startedMs, [string]$result) {
    $buffer.Add(('{0,8:F1} {1} {2}' -f $startedMs, $step, $result))
}
function Format-Call { '({0:F1}ms)' -f [ImeTrace]::LastMs }
function Format-Mode([int]$mode) { if ($mode -lt 0) { 'timeout' } else { '0x{0:X}' -f $mode } }
function Step-Read([string]$label) {
    $t = $clock.Elapsed.TotalMilliseconds
    $mode = [ImeTrace]::Read()
    Add-Entry $label $t ((Format-Mode $mode) + ' ' + (Format-Call))
    $mode
}
function Step-Set([bool]$native, [string]$label) {
    $t = $clock.Elapsed.TotalMilliseconds
    $mode = [ImeTrace]::Read()
    $readCall = Format-Call
    if ($mode -lt 0) { Add-Entry $label $t "read-timeout $readCall"; return }
    $bit = [ImeTrace]::IME_CMODE_NATIVE
    $wanted = if ($native) { $mode -bor $bit } else { $mode -band (-bnot $bit) }
    $sent = [ImeTrace]::Write($wanted)
    Add-Entry $label $t ("from {0} {1} to {2} sent={3} {4}" -f (Format-Mode $mode), $readCall, (Format-Mode $wanted), $sent, (Format-Call))
}
function Step-Tap([string]$label) {
    $t = $clock.Elapsed.TotalMilliseconds
    $sent = [ImeTrace]::TapShift()
    Add-Entry $label $t ("sent=$sent " + (Format-Call))
}
function Test-Native([int]$mode) { $mode -ge 0 -and ($mode -band [ImeTrace]::IME_CMODE_NATIVE) -ne 0 }

if ($DelayMs -gt 0) { Start-Sleep -Milliseconds $DelayMs }
$header = "$(Get-Date -Format 'yyyy-MM-ddTHH:mm:ss.fff') plan=$Plan " + [ImeTrace]::Locate()
$clock.Restart()

foreach ($step in $Plan.Split(',')) {
    $parts = $step.Trim().Split(':')
    switch ($parts[0]) {
        'read' {
            for ($i = 0; $i -lt [int]$parts[1]; $i++) {
                $null = Step-Read 'read'
                Start-Sleep -Milliseconds ([int]$parts[2])
            }
        }
        'set1' { Step-Set $true 'set1' }
        'set0' { Step-Set $false 'set0' }
        'tap' { Step-Tap 'tap' }
        'back' {
            $t = $clock.Elapsed.TotalMilliseconds
            $sent = 0
            for ($i = 0; $i -lt [int]$parts[1]; $i++) {
                if ([ImeTrace]::TapBackspace()) { $sent++ }
                Start-Sleep -Milliseconds $BackspaceGapMs
            }
            Add-Entry 'back' $t "sent=$sent/$($parts[1]) until $('{0:F1}' -f $clock.Elapsed.TotalMilliseconds)"
        }
        'text' {
            $text = -join ($parts[1].Split('+') | ForEach-Object { [char][Convert]::ToInt32($_, 16) })
            $t = $clock.Elapsed.TotalMilliseconds
            $sent = [ImeTrace]::SendText($text)
            Add-Entry 'text' $t ("units=$($text.Length) sent=$sent " + (Format-Call))
        }
        'sleep' { Start-Sleep -Milliseconds ([int]$parts[1]) }
        'algo' {
            # 照 ime.rs 的 switch_mode，目標是中文模式。
            $deadline = $clock.Elapsed.TotalMilliseconds + $SwitchDeadlineMs
            $attempts = 0
            $outcome = ''
            while (-not $outcome) {
                $current = Step-Read 'algo-read'
                if (Test-Native $current) {
                    Start-Sleep -Milliseconds $ImeSettleMs
                    $current = Step-Read 'algo-confirm'
                    if (Test-Native $current) { $outcome = 'switched'; break }
                }
                if ($attempts -eq $ImeSetAttempts -or $clock.Elapsed.TotalMilliseconds -ge $deadline) { $outcome = 'failed'; break }
                if ($attempts -eq 1 -and $current -ge 0) { Step-Tap 'algo-tap' } else { Step-Set $true 'algo-set1' }
                $attempts++
                Start-Sleep -Milliseconds $ImeSettleMs
            }
            Add-Entry 'algo-result' $clock.Elapsed.TotalMilliseconds "$outcome attempts=$attempts"
        }
        default { $buffer.Add("unknown step: $step") }
    }
}

# 全部做完才寫檔，免得寫檔的時間混進量到的間隔裡。
[System.IO.File]::WriteAllLines($LogPath, [string[]](@($header, 'start_ms step result (call duration)') + $buffer), $encoding)
