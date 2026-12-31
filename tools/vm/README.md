# 用 Hyper-V 虛擬機測試

在本機的 Hyper-V 虛擬機裡測 ForgotShift。按鍵從主機經由 Hyper-V 的虛擬鍵盤送進虛擬機，虛擬機裡的 ForgotShift 用正常模式執行，不用加 `--accept-simulated-keys`；測試期間主機可以照常使用。

這樣測出來的結果要標成「虛擬機、虛擬鍵盤」，不能當成真人打字：打的是固定的文字，按鍵間隔只加了一點隨機值，沒有真人的節奏、錯字與修改。

## 需要的東西

- Windows 11 專業版以上，已啟用 Hyper-V。
- 執行的帳號在 Hyper-V Administrators 群組。加進去之後要重新登入才生效。
- PowerShell 7（下面的指令都用 `pwsh` 執行）。
- 一份 Windows 11 的安裝 ISO。答案檔是照繁體中文的 Windows 11 企業評估版寫的：安裝 ISO 裡的第 1 個映像，語言 zh-TW，輸入法是微軟注音。2026-12-30 用的是 24H2（組建 26100.1742）；其他版本的 ISO 沒有試過。
- 一個放虛擬機的資料夾，位置是 `D:\ForgotShift-VM`。ISO 放這裡；虛擬機的磁碟檔、記錄、截圖和加密的密碼檔也在這裡，都不在 repo 裡。

資料夾的位置目前寫在腳本裡。`New-TestVm.ps1 -Root` 與 `Set-GuestCredential.ps1 -Path` 可以換位置，但其餘腳本讀密碼檔、寫送鍵記錄用的是 `VmGuest.psm1` 與 `VmInput.psm1` 裡的預設值，要換的話得一起改。

## 檔案

| 檔案 | 用途 |
|---|---|
| `Set-GuestCredential.ps1` | 設定虛擬機測試帳號的密碼。密碼自己輸入，加密後存在虛擬機的資料夾 |
| `New-TestVm.ps1` | 建立虛擬機，用答案檔無人值守安裝 Windows，並啟用評估版 |
| `autounattend.template.xml` | 答案檔的範本。本身沒有密碼，安裝時才填入 |
| `Start-TestSession.ps1` | 把 `ForgotShift.exe` 放進虛擬機並以正常模式啟動，連同觀察提示框的腳本 |
| `Invoke-TypingRun.ps1` | 在虛擬機的記事本打一批文字，數提示框出現幾次、Enter 有沒有被擋下 |
| `Invoke-LongRunCheck.ps1` | 等 ForgotShift 連續執行滿指定的時數，再量資源並確認提示、擋 Enter、轉換都正常 |
| `Start-ColdBoot.ps1` | 把虛擬機重新開機，準備好量「開機後第一次」才會發生的事 |
| `Invoke-ImeTrace.ps1` | 一邊在虛擬機裡追蹤輸入法模式，一邊照固定的順序送鍵，把記錄拿回主機並列出重點 |
| `Invoke-FadeTrace.ps1` | 量提示框出現與消失時，畫面上的顏色花多久、分幾步變化，用來確認是淡入淡出還是直接跳出 |
| `Start-StallTarget.ps1` | 在虛擬機開一個「出現中文字時會停頓」的測試視窗，停頓多久可以指定 |
| `Start-GuestLoad.ps1` | 讓虛擬機忙起來（處理器、磁碟、防毒掃描），或把負載停掉並回報有多忙 |
| `VmInput.psm1` | 送鍵、送滑鼠、擷取虛擬機的畫面 |
| `VmGuest.psm1` | 連進虛擬機、在登入的桌面上啟動程式、讀回檔案 |
| `Save-GuestScreen.ps1` | 在虛擬機裡擷取全彩的畫面（可以連拍），把圖檔拿回主機。README 的截圖與示範動畫用這一支 |
| `guest\Save-Screen.ps1` | 在虛擬機裡執行：擷取畫面，並記下 ForgotShift 各個視窗當時的位置 |
| `guest\Watch-Overlay.ps1` | 在虛擬機裡執行：記下提示框出現與消失的時間 |
| `guest\Trace-OverlayFade.ps1` | 在虛擬機裡執行：每隔幾毫秒讀一次提示框底色那一點的螢幕顏色，有變就記下來 |
| `guest\Trace-ImeSwitch.ps1` | 在虛擬機裡執行：記下輸入法模式的變化，也可以照指定的步驟切換模式、送 Backspace 與文字，診斷用 |
| `guest\Show-StallTarget.ps1` | 在虛擬機裡執行：只有一個文字方塊的視窗，第一次出現中文字時停頓指定的時間 |
| `guest\Start-CpuLoad.ps1` | 在虛擬機裡執行：讓一顆處理器核心忙碌指定的秒數 |
| `guest\Start-DiskLoad.ps1` | 在虛擬機裡執行：持續讀取一個資料夾底下的檔案指定的秒數 |
| `samples\` | 兩份固定的輸入：520 個英文單字、518 個中文字的注音按鍵 |

每支腳本開頭都有完整的說明與參數。

## 第一次設定

1. 把安裝 ISO 放進 `D:\ForgotShift-VM`。
2. 設定測試帳號的密碼。輸入時不會顯示，也不會寫進 repo、記錄檔或畫面：

   ```powershell
   pwsh -NoProfile -File tools\vm\Set-GuestCredential.ps1
   ```

3. 建立虛擬機並安裝 Windows：

   ```powershell
   pwsh -NoProfile -File tools\vm\New-TestVm.ps1
   ```

`New-TestVm.ps1` 做的事：

- 建立第 2 代虛擬機：4 核心、記憶體 4 到 6 GB、64 GB 的動態磁碟，不接網路。
- 把範本填上帳號與密碼，做成一片暫時的答案光碟。填好的答案檔含有明文密碼，只存在於暫存資料夾與那片光碟；安裝結束時（不論成功失敗）都會刪掉。
- 等到 Windows 裝好、測試帳號自動登入為止，期間定時截圖。
- 暫時接上網路讓評估版向微軟啟用，確認後把網路卡拔掉。
- 同名的虛擬機或磁碟檔已經存在就停下，不會覆蓋。

啟用評估版那一段是把手動執行成功的指令搬進腳本的，還沒有跟著整支腳本重跑過。

## 每次測試

1. 建置發行版：

   ```powershell
   cargo build --release --locked -p forgotshift-app
   ```

2. 讓虛擬機進入可以測試的狀態。這一步會把 `target\release\ForgotShift.exe` 複製進虛擬機（內容相同就不複製），啟動 ForgotShift 與觀察提示框的腳本：

   ```powershell
   pwsh -NoProfile -File tools\vm\Start-TestSession.ps1
   ```

3. 在虛擬機裡開要測的程式，從主機送鍵。例如打 `su3cl3` 再連按兩下 Shift：

   ```powershell
   Import-Module .\tools\vm\VmInput.psm1
   $keyboard = Get-VmDevice -VMName ForgotShiftTest -Kind Keyboard
   $shift = Get-VmKeyCode -Name Shift
   Send-VmText -Keyboard $keyboard -Text 'su3cl3'
   Send-VmKey -Keyboard $keyboard -Vk $shift
   Send-VmKey -Keyboard $keyboard -Vk $shift
   ```

4. 看結果。提示框出現與消失的時間在虛擬機的 `C:\ForgotShift\work\overlay.log`，ForgotShift 的資料夾是 `C:\ForgotShift\data`。畫面用 `Save-VmScreenshot` 擷取，檔案用 `VmGuest.psm1` 的 `Get-GuestText` 讀回。`Save-VmScreenshot` 拍到的只有 16 位元色，用來確認狀態；要放進 README 的圖用 `Save-GuestScreen.ps1`，它拍的是全彩、實際像素的畫面。

兩支現成的測試：

```powershell
pwsh -NoProfile -File tools\vm\Invoke-TypingRun.ps1 -Mode English -LinesPath tools\vm\samples\english-500-words.txt
pwsh -NoProfile -File tools\vm\Invoke-LongRunCheck.ps1 -ClickX 790 -ClickY 380
```

- 第一支開始前，虛擬機的記事本要開著 `C:\ForgotShift\work\t1.txt`。要一併測擋 Enter 的話，先把 `notepad.exe` 加進虛擬機裡「擋 Enter 的程式」清單。中文那一份用 `-Mode Chinese` 與 `samples\chinese-500-chars.keys.txt`。
- 第二支要點的輸入框所在的程式要在「擋 Enter 的程式」清單裡，例如用 Edge 開 `tools\enter-test.html`。`-ClickX`、`-ClickY` 是虛擬機畫面上輸入框裡的一點（像素），要照當時的畫面給。

要量開機後第一次轉換（例如查輸入法沒切成功的 `E402`），兩支接著用：

```powershell
pwsh -NoProfile -File tools\vm\Start-ColdBoot.ps1 -Name run1 -WithForgotShift -CleanNotepad
pwsh -NoProfile -File tools\vm\Invoke-ImeTrace.ps1 -Name run1 -Mode Convert -Plan read:4000:10 -ClickX 770 -ClickY 600
```

- 第一支做完會擷取一張畫面。先看過：要打字的地方要是空的，`-ClickX`、`-ClickY` 照那張畫面給。
- `-CleanNotepad` 會對虛擬機最上層的視窗送 `Ctrl+A`、`Delete`、`Ctrl+S`，只有記事本在最上層時才能加。
- 第二支印出的 `timeout` 表示輸入框所在的程式在 50 毫秒內沒有回應。
- 記事本的停頓要重新開機才碰得到，而且不是每次都有：2026-12-31 同一次開機裡關掉記事本重開 5 次，一次都沒有停頓。

要固定重現「對方的程式沒有回應」，改用會停頓的測試視窗。下面是停頓 1.1 秒、轉換之後接著打 `su3`：

```powershell
pwsh -NoProfile -File tools\vm\Start-StallTarget.ps1 -StallMs 1100
pwsh -NoProfile -File tools\vm\Invoke-ImeTrace.ps1 -Name stall-1100 -Mode Convert -Plan read:1800:10 -ClickX 1600 -ClickY 600 -TraceLeadSeconds 12 -ThenType su3
```

- 測試視窗啟動後不在最上層，`-ClickX`、`-ClickY` 照 `Start-StallTarget.ps1` 擷取的畫面給。每測一次就重新啟動一個，停頓才會重新開始算。
- `-UndoAfterSeconds 3` 會在轉換後 3 秒按 `Ctrl+Alt+U`。還原成功之後，那一段原文會進不提示清單，同一段再打就不會提示：下一次測試前先刪掉虛擬機裡的 `C:\ForgotShift\data\no-hint.json` 並重新啟動 ForgotShift。
- 從主機送鍵偶爾會慢：2026-12-31 有一次第一下 Shift 從按下到放開隔了 1.1 秒，不成為連按兩下。結果不對時先看 `D:\ForgotShift-VM\logs\input.log` 裡按鍵的時間。

要在真實的記事本看「對方的程式沒有回應」，可以讓防毒在量測時掃描。2026-12-31 量到：掃描進行中，記事本會反覆有幾百毫秒到 1 秒沒有回應；只讓處理器或磁碟忙碌則幾乎沒有影響。

```powershell
pwsh -NoProfile -File tools\vm\Start-ColdBoot.ps1 -Name scan1 -WithForgotShift -CleanNotepad
pwsh -NoProfile -File tools\vm\Start-GuestLoad.ps1 -DefenderScan
pwsh -NoProfile -File tools\vm\Invoke-ImeTrace.ps1 -Name scan1 -Mode Convert -Plan read:4000:10 -ClickX 770 -ClickY 600 -TraceLeadSeconds 45
pwsh -NoProfile -File tools\vm\Start-GuestLoad.ps1 -Stop
```

- 虛擬機很忙的時候，量測工具自己也會變慢，所以 `-TraceLeadSeconds` 要留長一點。
- 最後一行會印出負載是不是還在。處理器與磁碟的負載有時間限制，量完時已經結束的話，那一次不算數。
- 沒有回應的時間每次都落在不同的地方，轉換那一刻不一定碰得到，要多做幾次。

## 使用時要知道的事

- 從排程啟動的視窗不會取得焦點，要先用滑鼠點一下才能打字（`Send-VmMouseClick`）。
- 市集版的記事本第一次啟動要一兩分鐘才畫出來。
- 轉換成功之後輸入法是中文模式，下一次測試之前要先切回英文。打 `su3cl3` 看有沒有出現提示框，可以判斷目前是哪一種模式。
- 虛擬機平常不接網路。
- 2026-12-30 建的那一台虛擬機沒有睡眠與休眠（`powercfg /a` 回報全部不支援），睡眠喚醒不能在裡面測。
- 虛擬機裡只有 Windows PowerShell 5.1。`guest\` 底下的腳本要存成有 BOM 的 UTF-8，否則中文註解會把下一行程式吃掉。
- 連進虛擬機用的是 PowerShell Direct，不經過網路，但不快。在開發用的電腦上，建立一次連線約 10 到 20 秒。複製檔案的速度不穩定：同一個 3.7 MB 的 exe，2026-12-30 複製一次要 2 分多鐘，隔天不到 1 秒。
- 每一次送出的按鍵與滑鼠動作都會記在 `D:\ForgotShift-VM\logs\input.log`（時間、動作、鍵碼）。

## 不用的時候

虛擬機開著會佔 4 到 6 GB 的記憶體。關機：

```powershell
Stop-VM -Name ForgotShiftTest
```

要整台移除的話，先 `Remove-VM -Name ForgotShiftTest`，再自己刪掉 `D:\ForgotShift-VM`。這兩步都不能復原。
