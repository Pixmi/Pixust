<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/brand/pixust-logo-horizontal-dark.svg">
    <img src="assets/brand/pixust-logo-horizontal.svg" alt="Pixust" height="72">
  </picture>
</p>

<p align="center">
  <a href="README.md">English</a> · <b>繁體中文</b> · <a href="README.ja.md">日本語</a>
</p>

Pixust 是用 Rust 撰寫的輕量 Windows 工具，用來截圖、看圖、標註和轉檔。它只做幾件事，但要做得快：按下快捷鍵、框選範圍、把重點圈起來，然後傳出去。

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/screenshots/editor-dark.png">
    <img src="assets/screenshots/editor-light.png" alt="Pixust 編輯器：在範例報表上以矩形、箭頭、橢圓和螢光筆標註" width="868">
  </picture>
</p>

## 功能

- **截圖**：常駐在系統匣，程式很小（記憶體約 1.6 MB，閒置時不佔 CPU）。按 `PrintScreen` 或 `Alt+Shift+S` 後畫面會凍結，可以框選範圍、點選視窗，或按 `空白鍵` 擷取整個螢幕。截圖會複製到剪貼簿、存到 `圖片\Pixust`（也可以指定其他資料夾），並跳出通知，按一下就會用編輯器開啟。HDR 螢幕會以 HDR 擷取再做色調對應。
- **看圖**：流暢的縮放與平移，超大圖片也一樣；可以切換同一個資料夾裡的其他圖片。支援 GIF 與 WebP 動畫，照片會依 EXIF 方向自動轉正。
- **編輯**：裁切、旋轉、翻轉，以及鉛筆、螢光筆和圖形（直線、矩形、橢圓、箭頭）標註。手繪的矩形、圓形、直線或箭頭會自動修整成工整的圖形，按一次 `Ctrl+Z` 就能還原成手繪的樣子。標註之後還能選取、移動、刪除，可以完整復原／重做。存檔前不會動到原始檔案。
- **轉檔**：單張或批次（檔案與資料夾）轉成 PNG、JPEG、WebP（無損或有損）或 BMP。批次轉檔不會覆寫任何檔案。
- **格式**：可開啟 PNG、JPEG、WebP、GIF、BMP、TIFF、ICO、SVG／SVGZ，並透過 Windows 內建的解碼器開啟 HEIC、HEIF、AVIF、JPEG XR。
- **融入系統**：清爽的介面，淺色、深色主題可跟隨 Windows，提供繁體中文、英文、日文。可以登記到圖片檔的「開啟檔案」清單，也可以在登入 Windows 時自動啟動。

系統需求：Windows 10 或 11（x64）。

## 安裝

使用 [winget](https://learn.microsoft.com/windows/package-manager/winget/)：

```
winget install Pixmi.Pixust
```

或從 [Releases](https://github.com/Pixmi/Pixust/releases/latest) 下載：

- `Pixust-<版本>-setup-x64.exe`：安裝給目前的使用者，位置是 `%LOCALAPPDATA%\Pixust`，不需要系統管理員權限。可以在「Windows 設定 > 應用程式」解除安裝。
- `Pixust-<版本>-portable-x64.zip`：免安裝版，解壓縮到任何地方，執行 `pixust-daemon.exe` 即可。

檔案沒有程式碼簽章，第一次執行時 Windows SmartScreen 可能會跳出警告（按「其他資訊 > 仍要執行」）。

## 自行編譯

### 需要的工具

- **Rust**：MSVC 工具鏈（`x86_64-pc-windows-msvc`），1.88 以上，用 [rustup](https://rustup.rs) 安裝。
- **Visual Studio 2022 Build Tools**（或 Visual Studio），並勾選「使用 C++ 的桌面開發」工作負載，其中包含 MSVC 編譯器與 Windows SDK。建置時會用 SDK 的 `rc.exe` 嵌入圖示，用 `fxc.exe` 編譯 GPUI 的 shader。
- **PowerShell 7**（`pwsh`）：只有打包腳本需要。

### 建置與執行

```powershell
git clone <本儲存庫>
cd Pixust
cargo build --release

target\release\pixust-daemon.exe          # 啟動常駐程式（出現在系統匣）
target\release\pixust.exe 圖片.png         # 用編輯器開啟圖片
target\release\pixust.exe --settings       # 開啟設定頁
cargo test --workspace                     # 執行測試
```

`pixust.exe` 和 `pixust-daemon.exe` 要放在同一個資料夾，因為兩者會互相啟動：常駐程式會開啟編輯器，編輯器的截圖按鈕則透過 `pixust-daemon.exe --capture-once` 截圖。

### 打包

```powershell
pwsh scripts\package.ps1
```

會建置 release 版本，並產生：

- `dist\Pixust\`：可攜資料夾，執行其中的 `pixust-daemon.exe` 即可。
- `dist\pixust-setup.exe`：單一檔案的安裝程式。

安裝程式只安裝給目前的使用者（`%LOCALAPPDATA%\Pixust`），不需要系統管理員權限，會建立開始功能表捷徑並登記到「開啟檔案」清單；從 Windows 設定的「應用程式 > 已安裝的應用程式」解除安裝。安靜安裝：`pixust-setup.exe --quiet [--autostart]`。安裝程式沒有數位簽章，Windows SmartScreen 可能會跳出警告。

效能量測：設定環境變數 `PIXUST_PERF=1` 再啟動編輯器，每 120 幀（或停止繪製 500 ms 後）會把畫布繪製時間和 render 次數寫到 `%TEMP%\pixust-perf.txt`。

## 使用方式

### 截圖

| 操作 | 說明 |
|---|---|
| `PrintScreen` 或 `Alt+Shift+S` | 開始截圖（快捷鍵可在設定頁更改；也可以在系統匣圖示上按左鍵） |
| 拖曳 | 選取範圍 |
| 點一下 | 選取游標下的視窗 |
| `空白鍵`／`Enter` | 擷取游標所在的整個螢幕 |
| `Esc`／右鍵 | 取消 |

Windows 11 預設把 `PrintScreen` 交給系統的剪取工具。Pixust 第一次啟動時如果偵測到這個設定，會跳出通知告訴你在哪裡關閉。

在系統匣圖示上按右鍵可以：開啟最近的截圖、開啟圖片、開啟截圖資料夾、設定、結束。

### 編輯器快捷鍵

| 按鍵 | 功能 |
|---|---|
| `Ctrl+N`、截圖按鈕 | 新截圖：編輯器先隱藏，截完後直接載入（有未儲存的編輯會先詢問） |
| `Ctrl+O` | 開啟 |
| `Ctrl+S` | 儲存並覆寫原檔（預設會先詢問）；貼上的圖片或無法寫入的格式會改成另存新檔 |
| `Ctrl+Shift+S` | 另存新檔（其他格式請用工具列的「儲存與轉檔」選單） |
| `Ctrl+C`／`Ctrl+V` | 複製編輯後的圖片／貼上圖片，或開啟在檔案總管複製的圖片檔 |
| `Ctrl+Z`／`Ctrl+Y` | 復原／重做 |
| `Ctrl+,` | 設定 |
| `←`／`→`、`Home`／`End` | 上一張／下一張、第一張／最後一張 |
| `V` `P` `H` `S` `C` | 移動與選取、鉛筆、螢光筆、圖形、裁切 |
| `Delete` | 刪除選取的標註（`Backspace` 也可以）；沒有選取時把圖片移到資源回收桶。`Esc` 取消選取 |
| `Shift+Delete` | 永久刪除圖片（會先確認） |
| `R`／`Shift+R`、`F` | 向右／向左旋轉、水平翻轉 |
| `Enter`／`Esc` | 套用／取消裁切；`Esc` 也會關閉選單、回到移動工具 |
| 滾輪 | 以游標為中心縮放 |
| 中鍵拖曳、`空白鍵`＋拖曳 | 平移 |
| `Ctrl+0`、`Ctrl+1`、`Ctrl+=`／`Ctrl+-` | 符合視窗、實際大小、放大／縮小 |
| 畫圖形時按住 `Shift` | 正方形、正圓、45° 角 |

點工具列的鉛筆、螢光筆或圖形按鈕會展開選單，可以選擇色彩和粗細。每個工具各自記住自己的設定，按鈕會顯示目前的顏色。

裁切工具一開始會框住整張圖片：拖曳邊角或邊可以調整大小，拖曳框內可以移動，在框外拖曳則重新框選。

自動轉成圖形的功能可以在設定頁關閉。把多張圖片或資料夾拖進視窗會開啟批次轉檔頁；同名時會自動加上編號，不會覆寫。

### 設定

按右上角的齒輪、`Ctrl+,`，或系統匣選單開啟。設定存在 `HKCU\Software\Pixust`，改動立即生效，常駐程式也會跟著更新。

| 分類 | 項目 |
|---|---|
| 外觀 | 色系（跟隨系統／淺色／深色）、語言（English、繁體中文、日本語） |
| 截圖 | 是否使用 `PrintScreen`、自訂快捷鍵、截圖儲存位置、開機時自動啟動 |
| 編輯 | 手繪自動轉成圖形、覆寫前先詢問 |
| 儲存與轉檔 | JPEG 品質、WebP 無損或有損、WebP 品質 |
| 檔案 | 登記到「開啟檔案」清單、開啟 Windows 的預設應用程式設定 |
| 更新 | 立即檢查更新、每天自動檢查 |

Windows 不允許程式自行把自己設為預設應用程式，所以最後一步要由你在 Windows 設定中選擇。

常駐程式每天向 GitHub 查詢一次是否有新版本。有新版本時，編輯器的設定按鈕會出現小小的 `!`，滑鼠移過去會顯示新版本號，不會跳出通知。安裝版可以在設定頁一鍵更新：下載安裝程式、比對 release 附的 `SHA256SUMS.txt`（並驗證它帶有 Pixust 的簽章），再以安靜模式安裝；免安裝版則提供下載連結。不想自動檢查的話，可以在「設定 > 更新」關閉。

### 檔案格式

- **開啟**：PNG、JPEG、WebP、GIF、BMP、TIFF、ICO 由 Pixust 自己解碼；HEIC、HEIF、AVIF、JPEG XR 使用 Windows 已安裝的解碼器。HDR 圖片會轉成一般動態範圍顯示。
- **SVG**：SVG／SVGZ 會先畫成點陣圖再編輯（較小的圖放大到長邊 1024 px，最大 8192 px），存檔時改存成點陣格式。SVG 引用的外部檔案一律不讀取，只會顯示內嵌的圖片。
- **儲存**：PNG、JPEG、WebP、BMP，每色版 8 位元，16 位元的圖片存檔後會變成 8 位元。
- **動畫**：編輯與儲存的是目前這一格，批次轉檔取第一格；`Ctrl+S` 不會覆寫動畫檔。
- **中繼資料**：開啟時套用 EXIF 方向。儲存時保留 ICC 色彩描述與拍攝資訊，移除內嵌縮圖；裁切或標註過的圖片會移除全部 EXIF，避免預覽圖洩漏被裁掉或遮住的內容。

## 開發者資訊

程式架構與設計重點請見[英文版 README](README.md#how-it-is-built)。

## 授權

採用以下兩種授權，可任選其一：

- Apache License 2.0（[LICENSE-APACHE](LICENSE-APACHE)）
- MIT 授權（[LICENSE-MIT](LICENSE-MIT)）

除非你另外明確聲明，否則你有意提交到本專案的任何貢獻（依 Apache-2.0 授權的定義），都會以上述雙授權釋出，不附加其他條款或條件。
