<#
.SYNOPSIS
在虛擬機裡執行：開一個只有文字方塊的視窗，出現中文字時故意停頓一段時間，用來測對方的程式沒有回應時 ForgotShift 怎麼處理。

.DESCRIPTION
記事本的視窗第一次出現中文字時會停頓，但長短每次不同，也不是每次都有（見 tools\vm\README.md）。
這個視窗把停頓變成可以指定的：文字方塊裡第一次出現中文字的那一刻，視窗的執行緒睡 StallMs 毫秒，
這段時間它不處理任何訊息，查詢輸入法模式的訊息會逾時，和記事本停頓時相同。

- 只在「從沒有中文字變成有中文字」的那一次停頓。把文字全部刪掉之後會重新開始算，可以接著測下一次。
- 只是一個文字方塊，不讀也不存任何內容。
- 視窗沒有宣告支援高 DPI：150% 縮放時，螢幕上的位置與大小是參數的 1.5 倍。

要在登入的桌面工作階段裡執行。虛擬機裡只有 Windows PowerShell 5.1：這個檔案要存成有 BOM 的 UTF-8。
#>
param(
    [int]$StallMs = 800,
    [int]$X = 260,
    [int]$Y = 200,
    [int]$Width = 1000,
    [int]$Height = 420
)
$ErrorActionPreference = 'Stop'

Add-Type -AssemblyName System.Windows.Forms
Add-Type -AssemblyName System.Drawing
[System.Windows.Forms.Application]::EnableVisualStyles()

# 文字方塊用的字體大小（點）。大一點，擷取的畫面才看得清楚。
$FontPoints = 16
# 中日韓統一表意文字的範圍，用來判斷有沒有中文字。
$ChinesePattern = '[\u4e00-\u9fff]'

$form = New-Object System.Windows.Forms.Form
$form.Text = "ForgotShift 停頓測試（$StallMs 毫秒）"
$form.StartPosition = [System.Windows.Forms.FormStartPosition]::Manual
$form.Location = New-Object System.Drawing.Point($X, $Y)
$form.Size = New-Object System.Drawing.Size($Width, $Height)

$box = New-Object System.Windows.Forms.TextBox
$box.Multiline = $true
$box.Dock = [System.Windows.Forms.DockStyle]::Fill
$box.Font = New-Object System.Drawing.Font('Consolas', $FontPoints)
$form.Controls.Add($box)

$state = @{ HasChinese = $false }
$box.Add_TextChanged({
        $hasChinese = $box.Text -match $ChinesePattern
        if ($hasChinese -and -not $state.HasChinese) {
            # 停在處理訊息的執行緒上：這段時間別人送來的訊息都得等。
            [System.Threading.Thread]::Sleep($StallMs)
        }
        $state.HasChinese = $hasChinese
    })

[System.Windows.Forms.Application]::Run($form)
