# egui-kit

[English](README.en.md)

FEditor 與 mfm 共用的 egui 模組。

| Crate | 內容 | 依賴 egui |
|---|---|---|
| `egui-kit-syntax` | 逐行語法上色、內建語言、自訂語言檔（`*.conf`） | 否 |
| `egui-kit-scheme` | 配色格式、內建配色、自訂配色檔、轉成 `Visuals` | 是（0.38） |
| `egui-kit-tr` | 介面字串的翻譯掛鉤 | 否 |

## 使用方式

```toml
egui-kit-syntax = { git = "https://github.com/codemee/egui-kit.git", tag = "v0.1.0" }
egui-kit-scheme = { git = "https://github.com/codemee/egui-kit.git", tag = "v0.1.0" }
egui-kit-tr = { git = "https://github.com/codemee/egui-kit.git", tag = "v0.1.0" }
```

本機同時修改時，在應用程式的 `Cargo.toml` 暫時加上（不要提交）：

```toml
[patch."https://github.com/codemee/egui-kit.git"]
egui-kit-syntax = { path = "../egui-kit/crates/syntax" }
egui-kit-scheme = { path = "../egui-kit/crates/scheme" }
egui-kit-tr = { path = "../egui-kit/crates/tr" }
```

- **翻譯**：啟動時呼叫 `egui_kit_tr::set_translator(你的查表函式)`；沒接就顯示中文。
- **翻譯表**：放在各應用程式，用各 crate 的 `STRINGS` 清單檢查有沒有缺漏。
- **資料夾**：crate 不決定設定檔位置，語言檔與配色檔的資料夾由應用程式傳入。
- **語言檔優先順序**：`load_user_languages` 傳入多個資料夾時，前面的優先。

## 測試

```sh
cargo test
```

## 授權

[LICENSE-MIT](LICENSE-MIT) 或 [LICENSE-APACHE](LICENSE-APACHE)，擇一使用。
