# egui-kit

[English](README.en.md)

FEditor 與 mfm 共用的 egui 模組。

| Crate | 內容 | 依賴 egui |
|---|---|---|
| `egui-kit-syntax` | 逐行語法上色、內建語言、自訂語言檔（`*.conf`） | 否 |
| `egui-kit-scheme` | 配色格式、內建配色、自訂配色檔、轉成 `Visuals` | 是（0.38） |
| `egui-kit-tr` | 介面字串的翻譯掛鉤 | 否 |
| `egui-kit-markdown` | Markdown、數學式、Mermaid 與 DOT 圖的解析與繪製 | 是（0.38） |

## 使用方式

```toml
egui-kit-syntax = { git = "https://github.com/codemee/egui-kit.git", tag = "v0.2.4" }
egui-kit-scheme = { git = "https://github.com/codemee/egui-kit.git", tag = "v0.2.4" }
egui-kit-tr = { git = "https://github.com/codemee/egui-kit.git", tag = "v0.2.4" }
egui-kit-markdown = { git = "https://github.com/codemee/egui-kit.git", tag = "v0.2.4" }
```

本機同時修改時，在應用程式的 `Cargo.toml` 暫時加上（不要提交）：

```toml
[patch."https://github.com/codemee/egui-kit.git"]
egui-kit-syntax = { path = "../egui-kit/crates/syntax" }
egui-kit-scheme = { path = "../egui-kit/crates/scheme" }
egui-kit-tr = { path = "../egui-kit/crates/tr" }
egui-kit-markdown = { path = "../egui-kit/crates/markdown" }
```

- **翻譯**：啟動時呼叫 `egui_kit_tr::set_translator(你的查表函式)`；沒接就顯示中文。
- **翻譯表**：放在各應用程式，用各 crate 的 `STRINGS` 清單檢查有沒有缺漏。
- **資料夾**：crate 不決定設定檔位置，語言檔與配色檔的資料夾由應用程式傳入。
- **內建語言**：定義在 [`crates/syntax/languages`](crates/syntax/languages)，和自訂語言檔同一種格式，可以複製一份來改。格式見 `parse_language` 的說明。
- **語言檔優先順序**：`load_user_languages` 傳入多個資料夾時，前面的優先。

## egui-kit-markdown

```rust
egui_extras::install_image_loaders(ctx);             // 文件裡的圖片
egui_kit_markdown::set_host(egui_kit_markdown::Host {
    cjk_font: my_cjk_font,                           // 圖表裡的中文
    load_font: my_load_font,                         // 圖表的字型（必填，否則畫不出圖）
    ..Default::default()
});

let blocks = egui_kit_markdown::parse_markdown(&text);   // 可在背景執行緒
egui_kit_markdown::show(ui, &blocks, base_dir, 0, &mut sync);
if let Some(url) = egui_kit_markdown::take_clicked_link(ui.ctx()) {
    // 由應用程式決定怎麼開
}
```

| `Host` 欄位 | 用途 |
|---|---|
| `syntax_colors` | 程式碼區塊的上色 |
| `button` | 圖與公式上的複製、另存按鈕 |
| `load_font`、`default_font_name`、`cjk_font` | 圖表的字型 |
| `can_read` | 可不可以讀某個圖片檔 |
| `open_url` | 怎麼開網頁、信箱連結（在這裡限制可用的協定） |

## 測試

```sh
cargo test
```

## 授權

| Crate | 授權 |
|---|---|
| `egui-kit-syntax`、`egui-kit-scheme`、`egui-kit-tr` | [MIT](LICENSE-MIT) 或 [Apache-2.0](LICENSE-APACHE)，擇一使用 |
| `egui-kit-markdown` | [GPL-3.0-or-later](crates/markdown/LICENSE) |
