<#
.SYNOPSIS
端到端送鍵測試：在記事本裡自動打字，檢查 ForgotShift 的轉換與還原有沒有把文字換對。

.DESCRIPTION
這支腳本會真的送出按鍵。它只對自己開的記事本分頁送鍵：所有按鍵都經過同一個函式送出，
每次送之前都確認前景視窗是記事本、而且標題是這次的暫存檔名。不是的話按下的事件不送，
這一輪做完目前的步驟就停下；腳本自己已經按下的鍵會補送放開，免得卡住。
執行期間仍然不要碰鍵盤和滑鼠：確認和送出之間還是有極短的空檔。

兩種模式：

- e2e：打字、連按兩下 Shift，讓執行中的 ForgotShift 自己轉換。ForgotShift 要先用測試模式啟動：
  target\release\ForgotShift.exe --data-dir local\autotest --accept-simulated-keys
  （local\autotest\settings.json 要有 "first_run_done": true，否則會跳出首次執行視窗。）
- inject：不靠 ForgotShift，腳本自己送 Backspace 和中文，用來單獨測某個程式收不收得下按鍵。
  這時 ForgotShift 要關掉，否則它也會跟著轉換。

每一次的結果留在記事本裡，存成 local\e2e\ 底下的暫存檔再讀回來逐行比對。
加 -Undo 的時候，還原會把句子加進不提示清單，同一句再測就不會有提示。

.EXAMPLE
pwsh -NoProfile -File tools\e2e-notepad.ps1 -Mode e2e -Reps 20

.EXAMPLE
pwsh -NoProfile -File tools\e2e-notepad.ps1 -Mode e2e -Reps 1 -Typed 'ao6jp4wu6' -Expect 'ao6jp4wu6' -Undo

.EXAMPLE
pwsh -NoProfile -File tools\e2e-notepad.ps1 -Mode inject -Reps 10 -SetChinese none -SpinGapMs 8 -TextGapMs 10
#>
param(
    [int]$Reps = 20,
    [string]$Tag = 'e2e',
    # e2e：打 su3cl3 後連按兩下 Shift，讓執行中的 ForgotShift（測試模式）自己轉換。
    # inject：不靠 ForgotShift，腳本自己送 Backspace 和中文，用來單獨測送鍵。
    [ValidateSet('e2e', 'inject')][string]$Mode = 'e2e',
    [int]$KeyGapMs = 100,
    [int]$KeyHoldMs = 35,
    [int]$AfterTypeMs = 500,
    [int]$ShiftHoldMs = 50,
    [int]$ShiftGapMs = 120,
    [int]$AfterConvertMs = 900,
    # inject 模式的變化
    [switch]$ShiftTapsFirst,        # 送鍵之前先單獨按兩下 Shift（模仿使用者觸發轉換）
    [int]$AfterShiftMs = 30,        # 兩下 Shift 之後隔多久開始送鍵
    [ValidateSet('none', 'immediate', 'delayed')][string]$SetChinese = 'immediate',  # 送鍵之後何時把輸入法切成中文
    [int]$SetChineseDelayMs = 100,
    [int]$BsGapMs = 0,              # 每個 Backspace 之間的間隔；0 表示整批一次送出
    [int]$TextGapMs = 0,            # Backspace 送完到送中文之間的間隔（只有分批送時有效）
    [int]$CharGapMs = 0,            # 每個中文字之間的間隔；0 表示中文整批送出
    [switch]$BsOneBatch,            # Backspace 仍然整批送出，只把中文分開送
    [switch]$BsRepeat,              # Backspace 用連發的方式整批送出（按下六次、放開一次）
    [double]$SpinGapMs = -1,        # 一個一個送 Backspace，每個之間精確等待這麼多毫秒（可以是小數）
    [switch]$SelectLeft,            # 不用 Backspace：按住 Shift 往左選取（整批送出），再打中文蓋掉
    [switch]$Undo,                  # e2e：轉換之後按 Ctrl+Alt+U 還原，預期整行變回原本打的按鍵
    [int]$Count = 6,                # 要刪幾個字（測長句子時搭配 -Typed）
    [string]$Typed = 'su3cl3',      # 每一次先打的按鍵
    [string]$Expect = '你好'        # 每一行預期留下的文字，用來數有幾次完全正確
)
chcp 65001 > $null
[Console]::OutputEncoding = [System.Text.Encoding]::UTF8
$ErrorActionPreference = 'Stop'

Add-Type -TypeDefinition @'
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;

public static class K {
    [StructLayout(LayoutKind.Sequential)]
    public struct KEYBDINPUT { public ushort wVk; public ushort wScan; public uint dwFlags; public uint time; public IntPtr dwExtraInfo; }
    [StructLayout(LayoutKind.Explicit, Size = 40)]
    public struct INPUT { [FieldOffset(0)] public uint type; [FieldOffset(8)] public KEYBDINPUT ki; }
    [StructLayout(LayoutKind.Sequential)]
    struct RECT { public int l, t, r, b; }
    [StructLayout(LayoutKind.Sequential)]
    struct GUITHREADINFO { public int cbSize; public int flags; public IntPtr hwndActive, hwndFocus, hwndCapture, hwndMenuOwner, hwndMoveSize, hwndCaret; public RECT rcCaret; }
    delegate bool EnumProc(IntPtr h, IntPtr l);

    [DllImport("user32.dll", SetLastError = true)] static extern uint SendInput(uint n, INPUT[] p, int cb);
    [DllImport("user32.dll")] static extern uint MapVirtualKeyW(uint code, uint type);
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] static extern bool SetForegroundWindow(IntPtr h);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
    [DllImport("user32.dll")] static extern bool EnumWindows(EnumProc p, IntPtr l);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetWindowTextW(IntPtr h, StringBuilder s, int n);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr h);
    [DllImport("user32.dll")] static extern bool GetGUIThreadInfo(uint tid, ref GUITHREADINFO g);
    [DllImport("imm32.dll")] static extern IntPtr ImmGetDefaultIMEWnd(IntPtr h);
    [DllImport("user32.dll")] static extern IntPtr SendMessageTimeoutW(IntPtr h, uint msg, IntPtr w, IntPtr l, uint flags, uint timeout, out IntPtr result);

    const uint KEYUP = 2, UNICODE = 4;
    public const ushort VK_BACK = 0x08, VK_RETURN = 0x0D, VK_LSHIFT = 0xA0, VK_CONTROL = 0x11;

    static INPUT Make(ushort vk, ushort scan, uint flags) {
        INPUT i = new INPUT(); i.type = 1;
        i.ki.wVk = vk; i.ki.wScan = scan; i.ki.dwFlags = flags; i.ki.time = 0; i.ki.dwExtraInfo = IntPtr.Zero;
        return i;
    }
    // 設定之後，只有這個視窗在前景、而且標題還是我的檔名（記事本的分頁共用一個視窗）才送按鍵。
    public static IntPtr Target = IntPtr.Zero;
    public static string TargetName = "";
    // 曾經因為前景不對而沒有送出按鍵。
    public static bool Lost = false;
    // 這支腳本送出按下、還沒送出放開的鍵（虛擬鍵碼在高 16 位元，掃描碼或 Unicode 字元在低 16 位元）。
    static HashSet<uint> Down = new HashSet<uint>();
    static uint KeyOf(INPUT i) { return ((uint)i.ki.wVk << 16) | i.ki.wScan; }
    // 開始一次新的執行：指定目標，並清掉上一次留下的狀態（同一個 PowerShell 視窗重跑時，這個類別會沿用）。
    public static void Aim(IntPtr window, string name) { Target = window; TargetName = name; Lost = false; Down.Clear(); }
    public static bool OnTarget() {
        return Target == IntPtr.Zero || (GetForegroundWindow() == Target && Title(Target).Contains(TargetName));
    }
    // 所有按鍵都從這裡送出，所以每一次送之前都會確認前景。
    static bool Send(List<INPUT> list) {
        if (list.Count == 0) return true;
        if (!OnTarget()) {
            Lost = true;
            // 按下的事件不送。放開的事件只送「這支腳本先前按下、還沒放開」的那些，免得它們卡在按下的狀態；
            // 沒按過的鍵不能替別人放開（使用者可能正按著同一個鍵）。
            List<INPUT> ups = list.FindAll(delegate(INPUT i) { return (i.ki.dwFlags & KEYUP) != 0 && Down.Remove(KeyOf(i)); });
            if (ups.Count > 0) { INPUT[] u = ups.ToArray(); SendInput((uint)u.Length, u, 40); }
            return false;
        }
        foreach (INPUT i in list) { if ((i.ki.dwFlags & KEYUP) != 0) Down.Remove(KeyOf(i)); else Down.Add(KeyOf(i)); }
        INPUT[] a = list.ToArray();
        return SendInput((uint)a.Length, a, 40) == a.Length;
    }
    static void Pair(List<INPUT> list, ushort vk) {
        ushort scan = (ushort)MapVirtualKeyW(vk, 0);
        list.Add(Make(vk, scan, 0)); list.Add(Make(vk, scan, KEYUP));
    }
    public static string Title(IntPtr h) { StringBuilder s = new StringBuilder(512); GetWindowTextW(h, s, 512); return s.ToString(); }
    public static IntPtr FindByTitle(string part) {
        IntPtr found = IntPtr.Zero;
        EnumWindows(delegate(IntPtr h, IntPtr l) {
            if (IsWindowVisible(h) && Title(h).Contains(part)) { found = h; return false; }
            return true; }, IntPtr.Zero);
        return found;
    }
    public static bool Activate(IntPtr h) { return SetForegroundWindow(h); }
    public static bool Fg(IntPtr h) { return GetForegroundWindow() == h; }
    public static IntPtr Focus(IntPtr top) {
        uint pid; uint tid = GetWindowThreadProcessId(top, out pid);
        GUITHREADINFO g = new GUITHREADINFO(); g.cbSize = Marshal.SizeOf(typeof(GUITHREADINFO));
        if (GetGUIThreadInfo(tid, ref g) && g.hwndFocus != IntPtr.Zero) return g.hwndFocus;
        return top;
    }
    // 輸入法的轉換模式；讀不到回傳 -1。最低位元是 1 表示中文模式。
    public static long GetConv(IntPtr focus) {
        IntPtr ime = ImmGetDefaultIMEWnd(focus); if (ime == IntPtr.Zero) return -1;
        IntPtr r; IntPtr ok = SendMessageTimeoutW(ime, 0x0283, new IntPtr(1), IntPtr.Zero, 2, 200, out r);
        return ok == IntPtr.Zero ? -1 : r.ToInt64();
    }
    public static bool SetNative(IntPtr focus, bool native) {
        long mode = GetConv(focus); if (mode < 0) return false;
        long wanted = native ? (mode | 1) : (mode & ~1L);
        IntPtr ime = ImmGetDefaultIMEWnd(focus); IntPtr r;
        return SendMessageTimeoutW(ime, 0x0283, new IntPtr(2), new IntPtr(wanted), 2, 200, out r) != IntPtr.Zero;
    }
    public static void Tap(ushort vk, int holdMs) {
        ushort scan = (ushort)MapVirtualKeyW(vk, 0);
        List<INPUT> d = new List<INPUT>(); d.Add(Make(vk, scan, 0)); Send(d);
        Thread.Sleep(holdMs);
        List<INPUT> u = new List<INPUT>(); u.Add(Make(vk, scan, KEYUP)); Send(u);
    }
    // 不用按 Shift 就打得出這個字元的虛擬鍵碼；不支援的字元回傳 0。
    // 大千鍵盤用到的鍵：小寫英文字母、數字、空白，以及 ; , - . / 五個標點（ㄤ、ㄝ、ㄦ、ㄡ、ㄥ）。
    public static ushort VkFor(char c) {
        if (c >= 'a' && c <= 'z') return (ushort)(c - 'a' + 0x41);
        if (c >= '0' && c <= '9') return (ushort)c;
        switch (c) {
            case ' ': return 0x20;
            case ';': return 0xBA;
            case ',': return 0xBC;
            case '-': return 0xBD;
            case '.': return 0xBE;
            case '/': return 0xBF;
            default: return 0;
        }
    }
    // 像人一樣一個鍵一個鍵打。前景不對就停下，回傳 false。不支援的字元在開始前就由腳本擋下。
    public static bool TypePlain(string chars, int gapMs, int holdMs) {
        foreach (char c in chars) {
            ushort vk = VkFor(c);
            if (vk == 0) throw new ArgumentException("TypePlain 不支援這個字元：" + c);
            if (!OnTarget()) { Lost = true; return false; }
            Tap(vk, holdMs);
            Thread.Sleep(Math.Max(0, gapMs - holdMs));
        }
        return !Lost;
    }
    public static void Chord(ushort modifier, ushort vk) {
        ushort ms = (ushort)MapVirtualKeyW(modifier, 0), ks = (ushort)MapVirtualKeyW(vk, 0);
        List<INPUT> a = new List<INPUT>();
        a.Add(Make(modifier, ms, 0)); a.Add(Make(vk, ks, 0)); a.Add(Make(vk, ks, KEYUP)); a.Add(Make(modifier, ms, KEYUP));
        Send(a);
    }
    public static void Chord2(ushort mod1, ushort mod2, ushort vk) {
        ushort s1 = (ushort)MapVirtualKeyW(mod1, 0), s2 = (ushort)MapVirtualKeyW(mod2, 0), ks = (ushort)MapVirtualKeyW(vk, 0);
        List<INPUT> d = new List<INPUT>();
        d.Add(Make(mod1, s1, 0)); d.Add(Make(mod2, s2, 0)); d.Add(Make(vk, ks, 0)); Send(d);
        Thread.Sleep(60);
        List<INPUT> u = new List<INPUT>();
        u.Add(Make(vk, ks, KEYUP)); u.Add(Make(mod2, s2, KEYUP)); u.Add(Make(mod1, s1, KEYUP)); Send(u);
    }
    // 精確等待：系統的 Sleep 最小單位大約 15 毫秒，量不出更短的間隔。
    public static void Spin(double ms) {
        System.Diagnostics.Stopwatch w = System.Diagnostics.Stopwatch.StartNew();
        while (w.Elapsed.TotalMilliseconds < ms) { Thread.SpinWait(50); }
    }
    // 一個一個送 Backspace，每個之間精確等待 gapMs。
    public static void PacedBackspaces(int count, double gapMs) {
        for (int i = 0; i < count; i++) { if (!Burst(1, "")) return; if (gapMs > 0) Spin(gapMs); }
    }
    // 按住 Shift 往左選取 n 個字，整批送出。之後打的字會蓋掉選取的範圍。
    public static bool SelectLeft(int count) {
        ushort shift = (ushort)MapVirtualKeyW(VK_LSHIFT, 0), left = (ushort)MapVirtualKeyW(0x25, 0);
        List<INPUT> a = new List<INPUT>();
        a.Add(Make(VK_LSHIFT, shift, 0));
        for (int i = 0; i < count; i++) { a.Add(Make(0x25, left, 1)); a.Add(Make(0x25, left, 1 | KEYUP)); }
        a.Add(Make(VK_LSHIFT, shift, KEYUP));
        return Send(a);
    }
    // 像按住不放的連發：按下 n 次，最後只放開一次，整批送出。
    public static bool BurstRepeat(int backspaces) {
        ushort scan = (ushort)MapVirtualKeyW(VK_BACK, 0);
        List<INPUT> a = new List<INPUT>();
        for (int i = 0; i < backspaces; i++) a.Add(Make(VK_BACK, scan, 0));
        a.Add(Make(VK_BACK, scan, KEYUP));
        return Send(a);
    }
    // 和 ForgotShift 的 replace_text 相同：Backspace 和文字整批一次交給系統。
    public static bool Burst(int backspaces, string text) {
        List<INPUT> a = new List<INPUT>();
        for (int i = 0; i < backspaces; i++) Pair(a, VK_BACK);
        foreach (char c in text) { a.Add(Make(0, c, UNICODE)); a.Add(Make(0, c, UNICODE | KEYUP)); }
        return Send(a);
    }
}
'@

foreach ($ch in $Typed.ToCharArray()) {
    if ([K]::VkFor($ch) -eq 0) {
        "ABORT: -Typed 只能有小寫英文字母、數字、空白和 ; , - . / 這五個標點，不能有 '$ch'"
        exit 2
    }
}

# 暫存檔放在 repo 的 local\e2e\，那個資料夾不進版控。
$dir = Join-Path (Split-Path $PSScriptRoot -Parent) 'local\e2e'
New-Item -ItemType Directory -Force $dir > $null
$name = "fs-$Tag-$(Get-Date -Format 'HHmmss').txt"
$path = Join-Path $dir $name
[IO.File]::WriteAllText($path, '', [Text.UTF8Encoding]::new($false))
Start-Process notepad.exe -ArgumentList "`"$path`""

$hwnd = [IntPtr]::Zero
for ($i = 0; $i -lt 50 -and $hwnd -eq [IntPtr]::Zero; $i++) { Start-Sleep -Milliseconds 200; $hwnd = [K]::FindByTitle($name) }
if ($hwnd -eq [IntPtr]::Zero) { "ABORT: Notepad window for $name not found"; exit 2 }
Start-Sleep -Milliseconds 700
if (-not [K]::Fg($hwnd)) { [void][K]::Activate($hwnd); Start-Sleep -Milliseconds 500 }
if (-not [K]::Fg($hwnd)) { "ABORT: my Notepad window is not in the foreground (title: $([K]::Title([K]::GetForegroundWindow()).Length) chars)"; exit 3 }
"window: $([K]::Title($hwnd))"
[K]::Aim($hwnd, $name)

$focus = [K]::Focus($hwnd)
"conversion mode at start: $([K]::GetConv($focus))"
[void][K]::SetNative($focus, $false)
Start-Sleep -Milliseconds 300
"conversion mode after forcing English: $([K]::GetConv($focus))"

$bsTotal = 0.0
$modes = New-Object System.Collections.Generic.List[string]
$aborted = $false
for ($rep = 1; $rep -le $Reps; $rep++) {
    if (-not [K]::Fg($hwnd)) { "ABORT at rep ${rep}: lost the foreground"; $aborted = $true; break }
    if (-not [K]::TypePlain($Typed, $KeyGapMs, $KeyHoldMs)) { "ABORT at rep ${rep}: lost the foreground while typing"; $aborted = $true; break }
    Start-Sleep -Milliseconds $AfterTypeMs
    if (-not [K]::OnTarget()) { "ABORT at rep ${rep}: lost the foreground"; $aborted = $true; break }
    $before = [K]::GetConv($focus)

    if ($Mode -eq 'e2e' -or $ShiftTapsFirst) {
        [K]::Tap([K]::VK_LSHIFT, $ShiftHoldMs)
        Start-Sleep -Milliseconds $ShiftGapMs
        [K]::Tap([K]::VK_LSHIFT, $ShiftHoldMs)
    }
    if ($Mode -eq 'inject') {
        if ($ShiftTapsFirst) { Start-Sleep -Milliseconds $AfterShiftMs }
        $watch = [System.Diagnostics.Stopwatch]::StartNew()
        if ($BsGapMs -le 0 -and $TextGapMs -le 0 -and $CharGapMs -le 0 -and -not $BsOneBatch -and -not $BsRepeat -and $SpinGapMs -lt 0 -and -not $SelectLeft) {
            [void][K]::Burst($Count, '你好')
        } else {
            if ($SelectLeft) { [void][K]::SelectLeft($Count) }
            elseif ($SpinGapMs -ge 0) { [K]::PacedBackspaces($Count, $SpinGapMs) }
            elseif ($BsRepeat) { [void][K]::BurstRepeat($Count) }
            elseif ($BsOneBatch) { [void][K]::Burst($Count, '') }
            else { for ($b = 0; $b -lt $Count; $b++) { if (-not [K]::Burst(1, '')) { break }; if ($BsGapMs -gt 0) { [System.Threading.Thread]::Sleep($BsGapMs) } } }
            $bsTotal += $watch.Elapsed.TotalMilliseconds
            if ($TextGapMs -gt 0) { [System.Threading.Thread]::Sleep($TextGapMs) }
            if ($CharGapMs -gt 0) { foreach ($ch in '你好'.ToCharArray()) { if (-not [K]::Burst(0, [string]$ch)) { break }; [System.Threading.Thread]::Sleep($CharGapMs) } }
            else { [void][K]::Burst(0, '你好') }
        }
        if ($SetChinese -eq 'immediate') { [void][K]::SetNative($focus, $true) }
        elseif ($SetChinese -eq 'delayed') { Start-Sleep -Milliseconds $SetChineseDelayMs; [void][K]::SetNative($focus, $true) }
    }
    Start-Sleep -Milliseconds $AfterConvertMs
    $after = [K]::GetConv($focus)
    if ($Undo) {
        if (-not [K]::Fg($hwnd)) { "ABORT at rep ${rep}: lost the foreground"; $aborted = $true; break }
        [K]::Chord2([K]::VK_CONTROL, 0x12, 0x55)   # Ctrl+Alt+U
        Start-Sleep -Milliseconds 900
        $after = "$after>$([K]::GetConv($focus))"
    }
    $modes.Add("$before>$after")

    if ([K]::Lost -or -not [K]::OnTarget()) { "ABORT at rep ${rep}: lost the foreground"; $aborted = $true; break }
    [K]::Tap([K]::VK_RETURN, 30)
    Start-Sleep -Milliseconds 200
    # 回到英文模式，準備下一次。
    [void][K]::SetNative($focus, $false)
    Start-Sleep -Milliseconds 300
}

if ([K]::OnTarget()) {
    [K]::Chord([K]::VK_CONTROL, 0x53)   # Ctrl+S：存到我自己的暫存檔
    Start-Sleep -Milliseconds 1200
    # 這 1.2 秒裡使用者可能切到別的視窗或別的分頁。Chord 送之前會再確認一次，不對就不送。
    if ([K]::OnTarget()) {
        [K]::Chord([K]::VK_CONTROL, 0x57)   # Ctrl+W：只關我這一個分頁
        Start-Sleep -Milliseconds 500
    } else { "WARNING: lost the foreground after saving; my Notepad tab is left open" }
} else { "WARNING: not in the foreground at the end; file not saved by keys" }

$text = [IO.File]::ReadAllText($path, [Text.Encoding]::UTF8)
$lines = @($text -split "`r?`n" | Where-Object { $_ -ne '' })
"=== result ($Tag, mode=$Mode) ==="
"lines: $($lines.Count) of $Reps reps; aborted: $aborted"
$ok = @($lines | Where-Object { $_ -eq $Expect }).Count
"exactly '$Expect': $ok"
$n = 0
foreach ($l in $lines) { $n++; "{0,2}  {1,-14} conv {2}" -f $n, $l, $(if ($n -le $modes.Count) { $modes[$n - 1] } else { '' }) }
"distinct outcomes: " + (($lines | Group-Object | Sort-Object Count -Descending | ForEach-Object { "$($_.Name) x$($_.Count)" }) -join ' | ')
if ($bsTotal -gt 0) { "average time spent sending the Backspaces: {0:N1} ms per rep" -f ($bsTotal / [Math]::Max(1, $lines.Count)) }
