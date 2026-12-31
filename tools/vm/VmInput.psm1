<#
.SYNOPSIS
從主機把按鍵與滑鼠送進 Hyper-V 虛擬機，並擷取虛擬機的畫面（實測用）。

.DESCRIPTION
按鍵經由 Hyper-V 的虛擬鍵盤裝置（Msvm_Keyboard）進到虛擬機。虛擬機裡的程式收到的是鍵盤裝置的按鍵，
不是其他程式用 SendInput 送出的模擬按鍵；主機上的前景視窗不會收到任何東西。

執行的帳號要在 Hyper-V Administrators 群組。這個模組只送鍵、送滑鼠與截圖，不建立也不修改虛擬機。

每一次送出的動作都會寫進記錄檔（時間、動作、鍵碼），預設在 D:\ForgotShift-VM\logs\input.log，
用 Set-VmInputLog 可以換位置。
#>

Set-StrictMode -Version Latest

$script:Namespace = 'root\virtualization\v2'
$script:LogPath = 'D:\ForgotShift-VM\logs\input.log'

# Windows 的虛擬鍵碼（winuser.h）。
$script:Vk = @{
    Backspace = 0x08; Tab = 0x09; Enter = 0x0D; Shift = 0x10; Ctrl = 0x11; Alt = 0x12
    Esc = 0x1B; Space = 0x20; PageUp = 0x21; PageDown = 0x22; End = 0x23; Home = 0x24
    Left = 0x25; Up = 0x26; Right = 0x27; Down = 0x28; Insert = 0x2D; Delete = 0x2E
    Win = 0x5B; Apps = 0x5D
    F1 = 0x70; F2 = 0x71; F3 = 0x72; F4 = 0x73; F5 = 0x74; F6 = 0x75
    F7 = 0x76; F8 = 0x77; F9 = 0x78; F10 = 0x79; F11 = 0x7A; F12 = 0x7B
}

# 美式鍵盤上，不按 Shift 就打得出來的符號，對應的虛擬鍵碼（VK_OEM_*）。
$script:PlainSymbols = @{
    ';' = 0xBA; '=' = 0xBB; ',' = 0xBC; '-' = 0xBD; '.' = 0xBE; '/' = 0xBF; '`' = 0xC0
    '[' = 0xDB; '\' = 0xDC; ']' = 0xDD; "'" = 0xDE; ' ' = 0x20
}

# 要按住 Shift 才打得出來的符號，對應到同一個鍵不按 Shift 時的字元。
$script:ShiftedSymbols = @{
    '!' = '1'; '@' = '2'; '#' = '3'; '$' = '4'; '%' = '5'; '^' = '6'; '&' = '7'; '*' = '8'; '(' = '9'; ')' = '0'
    '_' = '-'; '+' = '='; '{' = '['; '}' = ']'; '|' = '\'; ':' = ';'; '"' = "'"; '<' = ','; '>' = '.'; '?' = '/'; '~' = '`'
}

function Set-VmInputLog {
    <# 指定記錄檔的位置。傳入空字串表示不寫記錄。 #>
    param([Parameter(Mandatory)][AllowEmptyString()][string]$Path)
    $script:LogPath = $Path
}

function Write-VmInputLog {
    param([string]$Message)
    if (-not $script:LogPath) { return }
    $line = '{0} {1}' -f (Get-Date -Format 'yyyy-MM-ddTHH:mm:ss.fff'), $Message
    Add-Content -Path $script:LogPath -Value $line -Encoding utf8
}

function ConvertTo-VmKeyStroke {
    <#
    .SYNOPSIS
    把一個字元換成美式鍵盤上的按鍵：虛擬鍵碼，以及要不要按住 Shift。換不出來就丟出錯誤。
    #>
    param([Parameter(Mandatory)][char]$Char)
    $text = [string]$Char
    if ($Char -cmatch '[a-z]') { return [pscustomobject]@{ Vk = [uint32][char]::ToUpperInvariant($Char); Shift = $false } }
    if ($Char -cmatch '[A-Z]') { return [pscustomobject]@{ Vk = [uint32]$Char; Shift = $true } }
    if ($Char -cmatch '[0-9]') { return [pscustomobject]@{ Vk = [uint32]$Char; Shift = $false } }
    if ($script:PlainSymbols.ContainsKey($text)) { return [pscustomobject]@{ Vk = [uint32]$script:PlainSymbols[$text]; Shift = $false } }
    if ($script:ShiftedSymbols.ContainsKey($text)) {
        $base = ConvertTo-VmKeyStroke -Char ([char]$script:ShiftedSymbols[$text])
        return [pscustomobject]@{ Vk = $base.Vk; Shift = $true }
    }
    throw "美式鍵盤打不出這個字元：U+$('{0:X4}' -f [int]$Char)"
}

function Get-VmKeyCode {
    <# 用名稱查虛擬鍵碼，例如 Enter、Shift、Left。 #>
    param([Parameter(Mandatory)][string]$Name)
    if (-not $script:Vk.ContainsKey($Name)) { throw "不認得的按鍵名稱：$Name" }
    [uint32]$script:Vk[$Name]
}

function Get-VmDevice {
    <#
    .SYNOPSIS
    取得虛擬機的虛擬鍵盤或滑鼠。虛擬機沒有在執行時，這些裝置送不進按鍵。
    #>
    param(
        [Parameter(Mandatory)][string]$VMName,
        [Parameter(Mandatory)][ValidateSet('Keyboard', 'Mouse')][string]$Kind
    )
    $vm = @(Get-CimInstance -Namespace $script:Namespace -ClassName Msvm_ComputerSystem -Filter "ElementName='$VMName'")
    if ($vm.Count -ne 1) { throw "找不到唯一一台名稱是 $VMName 的虛擬機（找到 $($vm.Count) 台）" }
    $class = if ($Kind -eq 'Keyboard') { 'Msvm_Keyboard' } else { 'Msvm_SyntheticMouse' }
    $device = @(Get-CimAssociatedInstance -InputObject $vm[0] -ResultClassName $class)
    if ($device.Count -lt 1) { throw "虛擬機 $VMName 沒有 $class 裝置" }
    $device[0]
}

function Invoke-VmDeviceMethod {
    param($Device, [string]$Method, [hashtable]$Arguments)
    $result = Invoke-CimMethod -InputObject $Device -MethodName $Method -Arguments $Arguments
    if ($result.ReturnValue -ne 0) { throw "$Method 失敗，回傳 $($result.ReturnValue)" }
}

function Send-VmKeyDown {
    param([Parameter(Mandatory)]$Keyboard, [Parameter(Mandatory)][uint32]$Vk)
    Invoke-VmDeviceMethod -Device $Keyboard -Method PressKey -Arguments @{ KeyCode = $Vk }
    Write-VmInputLog ("down 0x{0:X2}" -f $Vk)
}

function Send-VmKeyUp {
    param([Parameter(Mandatory)]$Keyboard, [Parameter(Mandatory)][uint32]$Vk)
    Invoke-VmDeviceMethod -Device $Keyboard -Method ReleaseKey -Arguments @{ KeyCode = $Vk }
    Write-VmInputLog ("up   0x{0:X2}" -f $Vk)
}

function Send-VmKey {
    <#
    .SYNOPSIS
    按一下一個鍵：按下、停 HoldMs 毫秒、放開。
    #>
    param(
        [Parameter(Mandatory)]$Keyboard,
        [Parameter(Mandatory)][uint32]$Vk,
        [int]$HoldMs = 60
    )
    Send-VmKeyDown -Keyboard $Keyboard -Vk $Vk
    try {
        Start-Sleep -Milliseconds $HoldMs
    } finally {
        # 就算中途被打斷，也要把鍵放開，不能讓它卡在按下的狀態。
        Send-VmKeyUp -Keyboard $Keyboard -Vk $Vk
    }
}

function Send-VmChord {
    <#
    .SYNOPSIS
    組合鍵：依序按下、停 HoldMs 毫秒、反向放開。例如 Ctrl+Alt+U 傳入 0x11、0x12、0x55。
    #>
    param(
        [Parameter(Mandatory)]$Keyboard,
        [Parameter(Mandatory)][uint32[]]$Vks,
        [int]$HoldMs = 60,
        [int]$StepMs = 30
    )
    $pressed = [System.Collections.Generic.List[uint32]]::new()
    try {
        foreach ($vk in $Vks) {
            Send-VmKeyDown -Keyboard $Keyboard -Vk $vk
            $pressed.Add($vk)
            Start-Sleep -Milliseconds $StepMs
        }
        Start-Sleep -Milliseconds $HoldMs
    } finally {
        for ($i = $pressed.Count - 1; $i -ge 0; $i--) {
            Send-VmKeyUp -Keyboard $Keyboard -Vk $pressed[$i]
        }
    }
}

function Send-VmText {
    <#
    .SYNOPSIS
    照美式鍵盤逐鍵打出一段英數字與符號。大寫字母與要 Shift 的符號會按住 Shift。

    .DESCRIPTION
    每個按鍵之間停 GapMs 毫秒，再加上 0 到 JitterMs 毫秒的隨機值；按住的時間是 HoldMs 加上 0 到 HoldJitterMs。
    給 Seed 可以讓隨機值重現。這只是讓間隔不要完全一樣，不能代表真人的打字節奏。
    #>
    param(
        [Parameter(Mandatory)]$Keyboard,
        [Parameter(Mandatory)][AllowEmptyString()][string]$Text,
        [int]$GapMs = 90,
        [int]$JitterMs = 60,
        [int]$HoldMs = 50,
        [int]$HoldJitterMs = 40,
        [int]$Seed = 0
    )
    $random = if ($Seed -ne 0) { [System.Random]::new($Seed) } else { [System.Random]::new() }
    $shift = Get-VmKeyCode -Name Shift
    foreach ($char in $Text.ToCharArray()) {
        $stroke = ConvertTo-VmKeyStroke -Char $char
        $hold = $HoldMs + $random.Next(0, $HoldJitterMs + 1)
        if ($stroke.Shift) {
            Send-VmKeyDown -Keyboard $Keyboard -Vk $shift
            try {
                Start-Sleep -Milliseconds 20
                Send-VmKey -Keyboard $Keyboard -Vk $stroke.Vk -HoldMs $hold
                Start-Sleep -Milliseconds 20
            } finally {
                Send-VmKeyUp -Keyboard $Keyboard -Vk $shift
            }
        } else {
            Send-VmKey -Keyboard $Keyboard -Vk $stroke.Vk -HoldMs $hold
        }
        Start-Sleep -Milliseconds ($GapMs + $random.Next(0, $JitterMs + 1))
    }
}

function Send-VmMouseClick {
    <#
    .SYNOPSIS
    把滑鼠移到虛擬機畫面上的一點再按一下。座標是虛擬機畫面的像素。Button：1 左鍵、2 右鍵、3 中鍵。
    #>
    param(
        [Parameter(Mandatory)]$Mouse,
        [Parameter(Mandatory)][int]$X,
        [Parameter(Mandatory)][int]$Y,
        [ValidateSet(1, 2, 3)][uint32]$Button = 1
    )
    Invoke-VmDeviceMethod -Device $Mouse -Method SetAbsolutePosition -Arguments @{ HorizontalPosition = $X; VerticalPosition = $Y }
    Start-Sleep -Milliseconds 80
    Invoke-VmDeviceMethod -Device $Mouse -Method ClickButton -Arguments @{ ButtonIndex = $Button }
    Write-VmInputLog ("click {0} at {1},{2}" -f $Button, $X, $Y)
}

function Save-VmScreenshot {
    <#
    .SYNOPSIS
    擷取虛擬機目前的畫面，存成 PNG。寬高要和虛擬機的解析度相同，圖才不會被縮放。
    #>
    param(
        [Parameter(Mandatory)][string]$VMName,
        [Parameter(Mandatory)][string]$Path,
        [Parameter(Mandatory)][uint16]$Width,
        [Parameter(Mandatory)][uint16]$Height
    )
    $vm = @(Get-CimInstance -Namespace $script:Namespace -ClassName Msvm_ComputerSystem -Filter "ElementName='$VMName'")
    if ($vm.Count -ne 1) { throw "找不到唯一一台名稱是 $VMName 的虛擬機（找到 $($vm.Count) 台）" }
    $service = Get-CimInstance -Namespace $script:Namespace -ClassName Msvm_VirtualSystemManagementService
    $result = Invoke-CimMethod -InputObject $service -MethodName GetVirtualSystemThumbnailImage -Arguments @{
        TargetSystem = $vm[0]; WidthPixels = $Width; HeightPixels = $Height
    }
    if ($result.ReturnValue -ne 0) { throw "擷取畫面失敗，回傳 $($result.ReturnValue)" }
    $data = [byte[]]$result.ImageData
    # 回傳的是每個像素 2 個位元組的 RGB565，由上到下、由左到右。
    $bytesPerPixel = 2
    $pixelBytes = [int]$Width * [int]$Height * $bytesPerPixel
    # 經由 CIM 取回時，資料前面多 4 個位元組，是整個陣列的長度（2026-12-30 在這台電腦上實測到的）。
    $prefixBytes = 4
    $start = 0
    if ($data.Length -eq $pixelBytes + $prefixBytes) {
        $start = $prefixBytes
    } elseif ($data.Length -ne $pixelBytes) {
        throw "畫面資料的長度不對：$($data.Length)，預期 $pixelBytes 或 $($pixelBytes + $prefixBytes)"
    }
    Add-Type -AssemblyName System.Drawing
    $bitmap = [System.Drawing.Bitmap]::new([int]$Width, [int]$Height, [System.Drawing.Imaging.PixelFormat]::Format16bppRgb565)
    try {
        $rect = [System.Drawing.Rectangle]::new(0, 0, [int]$Width, [int]$Height)
        $bits = $bitmap.LockBits($rect, [System.Drawing.Imaging.ImageLockMode]::WriteOnly, $bitmap.PixelFormat)
        try {
            $rowBytes = [int]$Width * $bytesPerPixel
            for ($row = 0; $row -lt [int]$Height; $row++) {
                $target = [IntPtr]::Add($bits.Scan0, $row * $bits.Stride)
                [System.Runtime.InteropServices.Marshal]::Copy($data, $start + $row * $rowBytes, $target, $rowBytes)
            }
        } finally {
            $bitmap.UnlockBits($bits)
        }
        $bitmap.Save($Path, [System.Drawing.Imaging.ImageFormat]::Png)
    } finally {
        $bitmap.Dispose()
    }
}

Export-ModuleMember -Function Set-VmInputLog, ConvertTo-VmKeyStroke, Get-VmKeyCode, Get-VmDevice,
    Send-VmKeyDown, Send-VmKeyUp, Send-VmKey, Send-VmChord, Send-VmText, Send-VmMouseClick, Save-VmScreenshot
