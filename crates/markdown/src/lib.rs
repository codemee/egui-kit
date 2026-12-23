//! Markdown 預覽：解析（[`model`]）與繪製，含數學式與 Mermaid／DOT 圖。
//!
//! 應用程式啟動時用 [`set_host`] 接上自己的配色、按鈕外觀與字型；沒接的部分用內建預設。
//! 介面字串透過 `egui-kit-tr` 翻譯。圖片要應用程式自己安裝 `egui_extras` 的圖片載入器。

mod host;
mod math;
mod mermaid;
mod model;
mod render;

pub use host::{Host, set_host};
pub use math::{MathImage, export_image as export_math_image, export_svg as export_math_svg};
pub use mermaid::set_font_family;
pub use model::{Block, Span, SpanImage, parse_markdown, parse_markdown_lines};
pub use render::{svg_menu, 
    HitTarget, LinkTarget, ScrollSync, classify_link, hits_seen, mono_font, set_search_highlight,
    show, take_clicked_link,
};

/// 搜尋標示用的比對方式：回傳 `text` 裡所有命中的位元組範圍（由前到後）。
pub type Matcher =
    std::sync::Arc<dyn Fn(&str) -> Vec<std::ops::Range<usize>> + Send + Sync + 'static>;

/// 圖與公式右上角的小按鈕。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Copy,
    Save,
}

/// 這個 crate 用到的介面字串（中文原文），供應用程式檢查翻譯表是否齊全。
pub const STRINGS: &[&str] = &[
    "圖的大小不正確",
    "圖太大",
    "找不到可用的字型",
    "正在繪圖…",
    "Mermaid 圖畫不出來：{}",
    "DOT 圖畫不出來：{}",
    "數學式有誤：{}",
    "複製 Mermaid 原始碼",
    "複製 DOT 原始碼",
    "複製文字",
    "複製圖片",
    "複製 SVG",
    "另存為 SVG…",
    "另存為 SVG",
    "SVG 圖檔",
    "另存為 PNG…",
    "另存為 PNG",
    "PNG 圖檔",
    "複製這張圖（原始碼、文字、圖片、SVG）",
    "另存這張圖（SVG、PNG 檔）",
    "無法儲存檔案：{}",
    "複製 LaTeX 原始碼",
    "複製這個公式（LaTeX、圖片、SVG）",
    "另存這個公式（SVG、PNG 檔）",
    "[圖片] {}",
    "複製這張圖（圖片、SVG）",
];
