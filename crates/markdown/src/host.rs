//! 由應用程式提供的部分。

use std::sync::OnceLock;

use crate::Button;

/// 應用程式的外觀與字型。用 `..Host::default()` 只覆寫需要的欄位。
#[derive(Clone, Copy)]
pub struct Host {
    /// 語法上色的顏色，依 `egui_kit_syntax::Kind` 的順序；第二個參數是不是深色。
    pub syntax_colors: fn(&egui::Context, bool) -> [egui::Color32; 7],
    /// 圖與公式上的小按鈕，第三個參數是滑鼠提示。
    pub button: fn(&mut egui::Ui, Button, &str) -> egui::Response,
    /// Mermaid 量字寬與繪字用的字型檔內容；`None` 取系統預設的等寬字型。
    pub load_font: fn(Option<&str>) -> Option<Vec<u8>>,
    /// `load_font(None)` 那個字型的家族名稱。
    pub default_font_name: fn() -> Option<String>,
    /// 中文後備字型。
    pub cjk_font: fn() -> Option<&'static [u8]>,
    /// 可不可以讀這個圖片檔；雲端硬碟尚未下載的檔案回 `false`，預覽就不會觸發下載。
    pub can_read: fn(&std::path::Path) -> bool,
    /// 點了網頁、信箱等連結。內容可能來自不可信的文件，要放行哪些協定由應用程式決定。
    pub open_url: fn(&egui::Context, &str),
}

impl Default for Host {
    fn default() -> Self {
        Self {
            syntax_colors: |_, dark| egui_kit_scheme::default_for(dark).syntax_colors(),
            button: |ui, button, tip| {
                let label = match button {
                    Button::Copy => "⧉",
                    Button::Save => "⤓",
                };
                ui.small_button(label).on_hover_text(tip)
            },
            load_font: |_| None,
            default_font_name: || None,
            cjk_font: || None,
            can_read: |_| true,
            open_url: |ctx, url| ctx.open_url(egui::OpenUrl::new_tab(url)),
        }
    }
}

static HOST: OnceLock<Host> = OnceLock::new();

/// 只有第一次呼叫有效。
pub fn set_host(host: Host) {
    let _ = HOST.set(host);
}

fn host() -> Host {
    #[cfg(not(test))]
    let fallback = Host::default;
    // 測試用系統字型，畫圖的測試才會真的執行
    #[cfg(test)]
    let fallback = || Host {
        load_font: |_| {
            [r"C:\Windows\Fonts\consola.ttf", "/System/Library/Fonts/Menlo.ttc"]
                .iter()
                .find_map(|path| std::fs::read(path).ok())
        },
        ..Host::default()
    };
    HOST.get().copied().unwrap_or_else(fallback)
}

pub(crate) fn syntax_colors(ctx: &egui::Context, dark: bool) -> [egui::Color32; 7] {
    (host().syntax_colors)(ctx, dark)
}

pub(crate) fn button(ui: &mut egui::Ui, button: Button, tip: &str) -> egui::Response {
    (host().button)(ui, button, tip)
}

pub(crate) fn load_font(name: Option<&str>) -> Option<Vec<u8>> {
    (host().load_font)(name)
}

pub(crate) fn default_font_name() -> Option<String> {
    (host().default_font_name)()
}

pub(crate) fn cjk_font() -> Option<&'static [u8]> {
    (host().cjk_font)()
}

pub(crate) fn can_read(path: &std::path::Path) -> bool {
    (host().can_read)(path)
}

pub(crate) fn open_url(ctx: &egui::Context, url: &str) {
    (host().open_url)(ctx, url)
}
