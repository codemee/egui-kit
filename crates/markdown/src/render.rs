//! 把區塊模型畫出來。

use crate::model::{Block, Span, SpanImage};
use crate::{Button, Matcher};
use egui::{self, RichText};
use egui_kit_tr::{t, tf};
use std::path::{Path, PathBuf};
// ───────── 搜尋命中的標示 ─────────
//
// 尋找面板開著、而且編輯區有「目前這一筆」時，預覽裡對應的那一處標上底色（和編輯區一樣只標這一筆）。
// 預覽沒有每個字在原文的位置，所以用「第幾筆」對應：目前這一筆所在的最上層區塊，
// 是那個區塊裡原文的第 k 筆，就標預覽這個區塊裡看得到的第 k 筆。
// 原文裡預覽看不到的地方（連結網址、參照式連結的定義、圍欄那一行）先排除再算；HTML 標籤與註解沒排除，
// 裡面剛好有命中時標的位置會差一筆。跨兩種樣式的命中（`foo**bar**` 搜 `foobar`）也找不到。

/// 目前這一筆的底色：半透明的黃，淺色與深色背景上都看得清楚字。
const HIGHLIGHT: egui::Color32 = egui::Color32::from_rgba_premultiplied(110, 85, 0, 110);

/// 目前這一筆：在第幾個最上層區塊、是那個區塊裡的第幾筆（從 0 算）。
/// 第三個值是 `true` 時，命中在連結的網址裡（預覽看不到網址）：第幾筆改成「第幾個連結」，標整個連結。
pub type HitTarget = (usize, usize, bool);

struct HighlightQuery {
    matcher: Matcher,
    target: Option<HitTarget>,
    /// 目標區塊裡到目前為止看過幾個連結，以及目前這個連結是不是目標。
    links_seen: std::sync::atomic::AtomicUsize,
    link_on: std::sync::atomic::AtomicBool,
    /// 正在畫的區塊就是目標所在的區塊。
    active: std::sync::atomic::AtomicBool,
    /// 目標區塊裡到目前為止看過幾筆。
    seen: std::sync::atomic::AtomicUsize,
}

fn highlight_id() -> egui::Id {
    egui::Id::unique("preview_search_highlight")
}

/// 每個畫面在畫預覽之前呼叫：`matcher` 是搜尋面板開著時的比對方式（回傳命中的位元組範圍），
/// `target` 是目前這一筆（沒有就不標）。
pub fn set_search_highlight(ctx: &egui::Context, matcher: Option<Matcher>, target: Option<HitTarget>) {
    use std::sync::{Arc, atomic::{AtomicBool, AtomicUsize}};
    let id = highlight_id();
    let Some(matcher) = matcher else {
        ctx.data_mut(|d| d.remove::<Arc<HighlightQuery>>(id));
        return;
    };
    let h = Arc::new(HighlightQuery {
        matcher,
        target,
        active: AtomicBool::new(false),
        seen: AtomicUsize::new(0),
        links_seen: AtomicUsize::new(0),
        link_on: AtomicBool::new(false),
    });
    ctx.data_mut(|d| d.insert_temp(id, h));
}

/// 開始畫最上層的第 `index` 個區塊。
fn begin_block(ctx: &egui::Context, index: usize) {
    use std::sync::atomic::Ordering::Relaxed;
    if let Some(h) = ctx.data(|d| d.get_temp::<std::sync::Arc<HighlightQuery>>(highlight_id())) {
        h.active.store(h.target.is_some_and(|t| t.0 == index), Relaxed);
        h.seen.store(0, Relaxed);
        h.links_seen.store(0, Relaxed);
        h.link_on.store(false, Relaxed);
    }
}

/// 畫到一段連結文字：`new_run` 是它和前一段不是同一個連結（一個連結裡有粗體等樣式會切成好幾段）。
/// 回傳這個連結是不是目標（命中在它的網址裡），是的話整個連結都要標。
fn link_is_target(ui: &egui::Ui, new_run: bool) -> bool {
    use std::sync::atomic::Ordering::Relaxed;
    let Some(h) = ui.ctx().data(|d| d.get_temp::<std::sync::Arc<HighlightQuery>>(highlight_id()))
    else {
        return false;
    };
    let (true, Some((_, k, true))) = (h.active.load(Relaxed), h.target) else {
        return false;
    };
    if new_run {
        h.link_on.store(h.links_seen.fetch_add(1, Relaxed) == k, Relaxed);
    }
    h.link_on.load(Relaxed)
}

/// 給測試用：目前這個區塊到現在看過幾筆命中。
pub fn hits_seen(ctx: &egui::Context) -> Option<usize> {
    ctx.data(|d| d.get_temp::<std::sync::Arc<HighlightQuery>>(highlight_id()))
        .map(|h| h.seen.load(std::sync::atomic::Ordering::Relaxed))
}

/// 這一段文字裡，目前這一筆的位元組範圍（不是目標、或沒在標示就是空的）。
/// 不管是不是目標，都會把這段裡的命中算進「看過幾筆」，所以每一段可見的文字都要呼叫一次，順序和原文一樣。
fn take_hits(ui: &egui::Ui, text: &str) -> Vec<std::ops::Range<usize>> {
    use std::sync::atomic::Ordering::Relaxed;
    let Some(h) = ui.ctx().data(|d| d.get_temp::<std::sync::Arc<HighlightQuery>>(highlight_id()))
    else {
        return Vec::new();
    };
    let (true, Some((_, k, false))) = (h.active.load(Relaxed), h.target) else {
        return Vec::new();
    };
    let found = (h.matcher)(text);
    let first = h.seen.fetch_add(found.len(), Relaxed);
    found
        .into_iter()
        .enumerate()
        .filter(|(i, _)| first + i == k)
        .map(|(_, r)| r)
        .collect()
}
/// 依命中的範圍把 `text` 切成一段一段：`(文字, 是不是命中)`，接起來等於原文。
fn split_by_ranges<'a>(text: &'a str, ranges: &[std::ops::Range<usize>]) -> Vec<(&'a str, bool)> {
    let mut out = Vec::new();
    let mut at = 0;
    for r in ranges {
        if r.start > at {
            out.push((&text[at..r.start], false));
        }
        out.push((&text[r.start..r.end], true));
        at = r.end;
    }
    if at < text.len() {
        out.push((&text[at..], false));
    }
    out
}

/// 位元組範圍換成字元範圍（排好的文字是用字元算位置的）。
fn to_char_ranges(text: &str, ranges: &[std::ops::Range<usize>]) -> Vec<std::ops::Range<usize>> {
    ranges
        .iter()
        .map(|r| {
            let a = text[..r.start].chars().count();
            a..a + text[r.start..r.end].chars().count()
        })
        .collect()
}

/// 在排好的文字（`galley`，左上角在 `origin`）裡替命中的字畫底色：每一列一塊，連續的字併成一塊。
/// 要在畫文字之前呼叫，底色才會在字的後面。
fn paint_highlights(
    painter: &egui::Painter,
    origin: egui::Pos2,
    galley: &egui::Galley,
    char_ranges: &[std::ops::Range<usize>],
) {
    if char_ranges.is_empty() {
        return;
    }
    let mut base = 0usize;
    for row in &galley.rows {
        let band = row.rect();
        let mut run: Option<(f32, f32)> = None;
        let flush = |run: &mut Option<(f32, f32)>| {
            if let Some((x0, x1)) = run.take() {
                let rect = egui::Rect::from_min_max(
                    egui::pos2(origin.x + x0, origin.y + band.min.y),
                    egui::pos2(origin.x + x1, origin.y + band.max.y),
                );
                painter.rect_filled(rect, 2.0, HIGHLIGHT);
            }
        };
        for (i, g) in row.glyphs.iter().enumerate() {
            let hit = char_ranges.iter().any(|r| r.contains(&(base + i)));
            if hit {
                let (x0, x1) = (row.pos.x + g.pos.x, row.pos.x + g.max_x());
                match run.as_mut() {
                    Some(r) => r.1 = x1,
                    None => run = Some((x0, x1)),
                }
            } else {
                flush(&mut run);
            }
        }
        flush(&mut run);
        base += row.glyphs.len() + usize::from(row.ends_with_newline);
    }
}

/// 圖片檔太大就不顯示。
const MAX_IMAGE_BYTES: u64 = 10 * 1024 * 1024;

/// 預覽與編輯區同步捲動用的資料：預覽每一幀把自己的捲動狀態填進來，也從這裡接收「請捲到某處」的要求。
#[derive(Default, Clone, Debug)]
pub struct ScrollSync {
    /// 要求這一幀把預覽捲到這個位置（像素，從內容頂端算起）；畫面讀走之後清掉。
    pub set_offset: Option<f32>,
    /// 點了文件內的連結（#標題）之後，要捲到的位置；畫面讀走之後清掉，優先於同步捲動。
    pub anchor_jump: Option<f32>,
    /// 預覽目前的捲動位置（像素）。只有可以同步的預覽（原文的 Markdown）才會更新。
    pub offset: f32,
    /// 預覽可視區的高度（像素）。
    pub viewport_h: f32,
    /// 最上層每個區塊頂端的位置（像素，從內容頂端算起），最後一個是整份內容的高度；空的表示這個預覽沒辦法同步。
    pub tops: Vec<f32>,
}

/// 在可捲動的區域裡畫出整份文件。`base_dir` 是來源檔案所在的資料夾（圖片的相對路徑以它為準），
/// `salt` 讓同時開著的多個預覽互不干擾。
pub fn show(
    ui: &mut egui::Ui,
    blocks: &[Block],
    base_dir: Option<&Path>,
    salt: u32,
    sync: &mut ScrollSync,
) {
            let mut area = egui::ScrollArea::vertical()
                .id_salt(("preview_md", salt))
                .auto_shrink([false, false]);
            if let Some(y) = sync.set_offset.take() {
                area = area.vertical_scroll_offset(y);
            }
            let mut tops = Vec::new();
            ui.ctx().data_mut(|d| d.insert_temp(heading_anchors_id(), HeadingAnchors::default()));
            let out = area.show(ui, |ui| {
                let origin = ui.cursor().top();
                ui.ctx().data_mut(|d| d.insert_temp(heading_anchors_id(), HeadingAnchors(Vec::new())));
                ui.ctx().data_mut(|d| d.insert_temp(content_top_id(), origin));
                ui.add_space(4.0);
                // 捲軸貼著窗格右邊，文字自己留右邊的空
                ui.set_max_width((ui.available_width() - 8.0).max(0.0));
                markdown(ui, blocks, base_dir, 0, Some((&mut tops, origin)));
                tops.push(ui.cursor().top() - origin); // 最後一個：整份內容的高度
            });
            sync.offset = out.state.clamped_offset().y;
            sync.viewport_h = out.inner_rect.height();
            sync.tops = tops;
            // 點了文件內的連結：找到對應的標題，下一幀捲過去
            if let Some(url) = ui.ctx().data_mut(|d| d.remove_temp::<String>(anchor_click_id())) {
                let anchors = ui.ctx().data(|d| d.get_temp::<HeadingAnchors>(heading_anchors_id())).unwrap_or_default();
                let top = ui.ctx().data(|d| d.get_temp::<f32>(content_top_id())).unwrap_or(0.0);
                if let Some(y) = find_heading(&anchors.0, &url) {
                    sync.anchor_jump = Some((y - top).max(0.0));
                    ui.ctx().request_repaint();
                }
            }
}

// ── Markdown ────────────────────────────────────────────────

fn markdown(
    ui: &mut egui::Ui,
    blocks: &[Block],
    base_dir: Option<&Path>,
    depth: usize,
    mut tops: Option<(&mut Vec<f32>, f32)>,
) {
    let body = egui::TextStyle::Body.resolve(ui.style()).size;
    for (i, block) in blocks.iter().enumerate() {
        // 最上層：記下每個區塊頂端的位置（相對內容頂端），同步捲動要用
        if let Some((tops, origin)) = tops.as_mut() {
            tops.push(ui.cursor().top() - *origin);
        }
        if depth == 0 {
            begin_block(ui.ctx(), i);
        }
        match block {
            Block::Heading(level, spans) => {
                let scale = [1.9, 1.6, 1.35, 1.2, 1.05, 1.0][usize::from(level.clamp(&1, &6) - 1)];
                // 標題前後都要留足空間：前面和上一段分開，後面不要黏著內容
                note_heading(ui, spans, ui.cursor().top());
                ui.add_space(if i == 0 { 4.0 } else { 14.0 });
                inline(ui, spans, Some(body * scale), true, base_dir);
                ui.add_space(4.0);
                if *level <= 2 {
                    ui.separator();
                }
                ui.add_space(8.0);
            }
            Block::Paragraph(spans) => {
                inline(ui, spans, None, false, base_dir);
                // 清單與引用裡的段落靠緊一點
                ui.add_space(if depth == 0 { 8.0 } else { 2.0 });
            }
            Block::Code { lang, text } if is_diagram(lang) => match crate::mermaid::render(ui.ctx(), &diagram_source(lang, text), ui.available_width(), diagram_scale(ui, lang), crate::mermaid::Look::from_visuals(ui.visuals())) {
                crate::mermaid::Drawn::Ready(diagram) => {
                    take_hits(ui, text); // 圖裡的字標不了，只算筆數
                    // 圖已經依這個寬度取樣成整數像素；貼在整數像素的位置，才不會被重新取樣而變糊
                    let (rect, response) = ui.allocate_exact_size(diagram.size, egui::Sense::click());
                    let rect = egui::emath::GuiRounding::round_to_pixels(rect, ui.pixels_per_point());
                    ui.painter().image(
                        diagram.texture.id(),
                        rect,
                        egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                        egui::Color32::WHITE,
                    );
                    diagram_menu(ui, rect, &response, lang, text);
                    ui.add_space(6.0);
                }
                crate::mermaid::Drawn::Busy(stale) => {
                    take_hits(ui, text);
                    // 還在背景畫：有之前的版本就先拿來頂著（縮到放得下），沒有就留一小塊空間寫「正在繪圖」
                    match stale {
                        Some(old) => {
                            let scale = (ui.available_width() / old.size.x).min(1.0);
                            let (rect, _) = ui.allocate_exact_size(old.size * scale, egui::Sense::hover());
                            ui.painter().image(
                                old.texture.id(),
                                rect,
                                egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                                egui::Color32::WHITE,
                            );
                        }
                        None => {
                            ui.add_space(4.0);
                            ui.label(RichText::new(t("正在繪圖…")).weak());
                            ui.add_space(24.0);
                        }
                    }
                    ui.add_space(6.0);
                }
                crate::mermaid::Drawn::Failed(message) => {
                    // 畫不出來就顯示原文，並說明原因
                    code_block(ui, "", text);
                    ui.colored_label(
                        ui.visuals().error_fg_color,
                        if lang.eq_ignore_ascii_case("mermaid") { tf!("Mermaid 圖畫不出來：{}", message) } else { tf!("DOT 圖畫不出來：{}", message) },
                    );
                    ui.add_space(6.0);
                }
            },
            Block::Code { lang, text } => code_block(ui, lang, text),
            Block::Quote(inner) => {
                // 引用：前後空開，整塊淡底、左邊一條粗線，內容往右內縮，才一眼看得出是引用
                // 底色和左線都用強調色的淡色（不是灰），才不會和行內程式碼的灰底混在一起
                let (bar, fill) = {
                    let accent = ui.visuals().hyperlink_color;
                    (tint(accent, 150), tint(accent, 24))
                };
                ui.add_space(6.0);
                let background = ui.painter().add(egui::Shape::Noop);
                let r = ui.horizontal(|ui| {
                    ui.add_space(16.0);
                    ui.vertical(|ui| {
                        // 底色撐滿到窗格右邊，和程式碼區塊一樣寬
                        ui.set_min_width(ui.available_width());
                        ui.add_space(6.0);
                        markdown(ui, inner, base_dir, depth + 1, None);
                        ui.add_space(2.0);
                    });
                });
                let rect = r.response.rect;
                ui.painter().set(
                    background,
                    egui::Shape::rect_filled(rect, egui::CornerRadius::same(4), fill),
                );
                ui.painter().rect_filled(
                    egui::Rect::from_min_size(rect.min, egui::vec2(4.0, rect.height())),
                    egui::CornerRadius::same(2),
                    bar,
                );
                ui.add_space(10.0);
            }
            Block::List { start, items } => {
                for (n, item) in items.iter().enumerate() {
                    ui.horizontal_top(|ui| {
                        let marker = match start {
                            Some(s) => format!("{}.", s + n as u64),
                            None => "•".to_owned(),
                        };
                        ui.add_space(8.0 + 8.0 * depth.min(3) as f32);
                        // 符號的行高要和內文一樣（內文放寬了行距），不然兩者的位置會差一截
                        ui.label(RichText::new(marker).line_height(Some(body * LINE_SPACING)));
                        ui.vertical(|ui| markdown(ui, item, base_dir, depth + 1, None));
                    });
                    ui.add_space(2.0);
                }
                ui.add_space(4.0);
            }
            Block::Table { header, rows, align } => {
                md_table(ui, header, rows, align, depth, i, base_dir);
                ui.add_space(14.0);
            }
            Block::FrontMatter(fields) => {
                for (key, value) in fields {
                    take_hits(ui, key);
                    take_hits(ui, value);
                }
                front_matter(ui, fields)
            }
            Block::Math(tex) => display_math(ui, tex, i),
            Block::Rule => {
                ui.add_space(4.0);
                ui.separator();
                ui.add_space(4.0);
            }
            Block::Image(img) => {
                show_image(ui, img, base_dir, true);
                ui.add_space(6.0);
            }
        }
    }
}

/// 這個程式碼區塊的語言標籤是不是要畫成圖：`mermaid`，或 DOT（`dot`、`graphviz`、`gv`）。
fn is_diagram(lang: &str) -> bool {
    matches!(lang.to_ascii_lowercase().as_str(), "mermaid" | "dot" | "graphviz" | "gv")
}

/// 交給繪圖器的來源文字：DOT 帶上記號，繪圖器才知道要用哪一種轉換。
fn diagram_source(lang: &str, text: &str) -> String {
    if lang.eq_ignore_ascii_case("mermaid") {
        text.to_owned()
    } else {
        format!("{}{text}", crate::mermaid::DOT_PREFIX)
    }
}
/// 圖的放大倍率。圖的字級是固定的 14，跟著預覽字級放大縮小（Ctrl ＋／－ 時圖跟著變）；Mermaid 與 DOT 相同。
fn diagram_scale(ui: &egui::Ui, _lang: &str) -> f32 {
    egui::TextStyle::Body.resolve(ui.style()).size / 14.0
}

/// 一個段落的行內內容：每個樣式一段，接在一起自動換行。
fn inline(
    ui: &mut egui::Ui,
    spans: &[Span],
    size: Option<f32>,
    bold: bool,
    base_dir: Option<&Path>,
) {
    if spans.is_empty() {
        return;
    }
    // 行距：內文放寬一些，行內程式碼的灰底才不會上下黏在一起
    let em = size.unwrap_or_else(|| egui::TextStyle::Body.resolve(ui.style()).size);
    let mut line_height = em * LINE_SPACING;
    if spans.iter().any(|s| s.math) {
        line_height += 2.0 * math_overhang(ui, spans, em, line_height);
    }
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        for (si, s) in spans.iter().enumerate() {
            if s.math {
                inline_math(ui, &s.text, size, line_height);
                continue;
            }
            // 一段文字的樣式（命中標示時一段會切成好幾塊，每塊都要同樣的樣式）
            let styled = |text: &str| {
                let mut rich = RichText::new(text).line_height(Some(line_height));
                if let Some(size) = size {
                    rich = rich.size(size);
                }
                if bold || s.bold {
                    rich = rich.strong();
                }
                if s.italic {
                    rich = rich.italics();
                }
                if s.strike {
                    rich = rich.strikethrough();
                }
                rich
            };
            let mut rich = styled(&s.text);
            let hits = take_hits(ui, &s.text);
            let mut chip_h = 0.0;
            let mut marker_lh = 0.0;
            if s.code {
                // 標題裡的行內程式碼跟著標題的大小，其他的比內文略小
                // 灰底自己畫（圓角、只比字高一點），不用文字的底色（它會撐滿整個行高）
                let mono = size.map_or_else(|| mono_font(ui, 0.9), egui::FontId::monospace);
                chip_h = chip_height(&mono);
                marker_lh = line_height + 0.5;
                rich = rich.line_height(Some(marker_lh)).font(mono);
                if s.link.is_some() {
                    rich = rich.background_color(ui.visuals().code.bg_color);
                }
            }
            if let Some(img) = &s.image {
                show_image(ui, img, base_dir, false);
                continue;
            }
            if s.kbd {
                key_cap(ui, &s.text);
                continue;
            }
            let mut char_hits = to_char_ranges(&s.text, &hits);
            match &s.link {
                Some(url) => {
                    // 命中在這個連結的網址裡：整個連結都標
                    let prev = si.checked_sub(1).and_then(|p| spans[p].link.as_deref());
                    if link_is_target(ui, prev != Some(url.as_str())) {
                        char_hits = std::iter::once(0..s.text.chars().count()).collect();
                    }
                    let link = link_label(ui, rich, &char_hits);
                    handle_link(ui, link, url, base_dir);
                }
                None if s.code => {
                    let fill = ui.visuals().code.bg_color;
                    let color = ui.visuals().text_color();
                    ui.add_space(CHIP_PAD_X);
                    let (pos, galley, response) = egui::Label::new(rich.color(color)).layout_in_ui(ui);
                    if ui.is_rect_visible(response.rect) {
                        // 一列一列畫（換行時前一列可能是空的，不能直接用整個標籤的範圍）
                        paint_chips(ui.painter(), pos, &galley, marker_lh, chip_h, fill);
                        paint_highlights(ui.painter(), pos, &galley, &char_hits);
                        ui.painter().galley(pos, galley, color);
                    }
                    ui.add_space(CHIP_PAD_X);
                }
                None if !hits.is_empty() => {
                    // 命中的字加底色：切成一塊一塊，接在一起照樣自動換行
                    for (piece, hit) in split_by_ranges(&s.text, &hits) {
                        let piece = styled(piece);
                        ui.label(if hit { piece.background_color(HIGHLIGHT) } else { piece });
                    }
                }
                None => {
                    ui.label(rich);
                }
            }
        }
    });
}

/// 畫一段連結文字（連結色加底線，可點）。底線自己畫：egui 的底線跟著每個字的字型基線走，
/// 中英文夾雜時（英文與備用的中文字型基線不同）底線會高低不齊，這裡每一列統一用同一個高度。
fn link_label(
    ui: &mut egui::Ui,
    rich: RichText,
    hits: &[std::ops::Range<usize>],
) -> egui::Response {
    let color = ui.visuals().hyperlink_color;
    let (pos, galley, response) = egui::Label::new(rich.color(color))
        .sense(egui::Sense::click())
        .layout_in_ui(ui);
    if ui.is_rect_visible(response.rect) {
        paint_highlights(ui.painter(), pos, &galley, hits);
        let stroke = egui::Stroke::new(1.0, color);
        for row in &galley.rows {
            let (Some(first), Some(last)) = (row.glyphs.first(), row.glyphs.last()) else {
                continue;
            };
            let base = row.glyphs.iter().map(|g| g.pos.y).fold(f32::MIN, f32::max);
            let y = pos.y + row.pos.y + base + 1.0;
            let x0 = pos.x + row.pos.x + first.pos.x;
            let x1 = pos.x + row.pos.x + last.max_x();
            ui.painter().hline(x0..=x1, y, stroke);
        }
        ui.painter().galley(pos, galley, color);
    }
    response
}

/// 在排好的文字裡替連結的字畫底線：每一列統一高度，連續的同一個連結畫成一條。
/// 回傳每一段連結的範圍與它是第幾個 `Span`（`cell_job` 一個 `Span` 一段文字），讓呼叫的人放上可以點的區域。
fn paint_link_underlines(
    painter: &egui::Painter,
    origin: egui::Pos2,
    galley: &egui::Galley,
    link_color: egui::Color32,
    spans: &[Span],
) -> Vec<(egui::Rect, usize)> {
    let stroke = egui::Stroke::new(1.0, link_color);
    // 每個字元屬於哪個連結（儲存格的文字沒有換行字元，字元順序與排好的字一一對應）
    let mut owner: Vec<Option<usize>> = Vec::new();
    for (k, section) in galley.job.sections.iter().enumerate() {
        let n = galley.job.text[section.byte_range.start.0..section.byte_range.end.0].chars().count();
        let is_link = spans.get(k).is_some_and(|s| s.link.is_some());
        owner.extend(std::iter::repeat_n(is_link.then_some(k), n));
    }
    let mut runs = Vec::new();
    let mut index = 0;
    for row in &galley.rows {
        let start = index;
        index += row.glyphs.len();
        let link_of = |i: usize| owner.get(i).copied().flatten();
        let base = row
            .glyphs
            .iter()
            .enumerate()
            .filter(|(i, _)| link_of(start + i).is_some())
            .map(|(_, g)| g.pos.y)
            .fold(f32::MIN, f32::max);
        let y = origin.y + row.pos.y + base + 1.0;
        let shift = origin.to_vec2() + row.pos.to_vec2();
        let mut run: Option<(usize, egui::Rect)> = None;
        let mut flush = |run: &mut Option<(usize, egui::Rect)>| {
            if let Some((k, r)) = run.take() {
                painter.hline(r.left()..=r.right(), y, stroke);
                runs.push((r, k));
            }
        };
        for (i, g) in row.glyphs.iter().enumerate() {
            match link_of(start + i) {
                Some(k) => {
                    let r = g.logical_rect().translate(shift);
                    match run {
                        Some((cur, ref mut rect)) if cur == k => *rect = rect.union(r),
                        _ => {
                            flush(&mut run);
                            run = Some((k, r));
                        }
                    }
                }
                None => flush(&mut run),
            }
        }
        flush(&mut run);
    }
    runs
}
/// 數學式的圖畫在這個大小的字級上：獨立公式比內文略大。
const DISPLAY_MATH_SCALE: f32 = 1.2;

/// 獨立一行的數學式（`$$…$$`）：置中；太寬就左右捲動；有誤時顯示原文與原因。
fn display_math(ui: &mut egui::Ui, tex: &str, index: usize) {
    let body = egui::TextStyle::Body.resolve(ui.style()).size;
    let color = ui.visuals().text_color();
    // 公式是一張圖，標不到字：命中的是這個公式，就把整個公式墊上底色
    match crate::math::render(ui.ctx(), tex, true, body * DISPLAY_MATH_SCALE, color) {
        Ok(image) => {
            let hit = !take_hits(ui, tex).is_empty();
            ui.add_space(4.0);
            let draw = |ui: &mut egui::Ui| {
                let (rect, response) = ui.allocate_exact_size(image.size, egui::Sense::click());
                let rect = egui::emath::GuiRounding::round_to_pixels(rect, ui.pixels_per_point());
                if hit {
                    ui.painter().rect_filled(rect.expand(2.0), 3.0, HIGHLIGHT);
                }
                paint_math(ui.painter(), &image, rect);
                math_menu(ui, rect, &response, tex, true);
            };
            if image.size.x <= ui.available_width() {
                ui.vertical_centered(draw);
            } else {
                egui::ScrollArea::horizontal()
                    .id_salt(ui.scope_id().with(("display_math", index)))
                    .auto_shrink([false, true])
                    .show(ui, draw);
            }
            ui.add_space(8.0);
        }
        Err(message) => {
            code_block(ui, "", &format!("$$\n{tex}\n$$"));
            ui.colored_label(ui.visuals().error_fg_color, tf!("數學式有誤：{}", message));
            ui.add_space(6.0);
        }
    }
}

/// 這個字級的文字，在高 `line_height` 的一行裡，基線離行的上緣多遠（點）。
fn text_ascent(ui: &egui::Ui, em: f32, line_height: f32) -> f32 {
    let mut sample = egui::text::LayoutJob::default();
    sample.append(
        "x",
        0.0,
        egui::text::TextFormat {
            font_id: egui::FontId::new(em, egui::TextStyle::Body.resolve(ui.style()).family),
            line_height: Some(line_height),
            ..Default::default()
        },
    );
    let galley = ui.painter().layout_job(sample);
    galley.rows.first().map_or(em, |row| {
        row.pos.y + row.glyphs.first().map_or(em, |g| g.pos.y)
    })
}

/// 一段文字裡的行內公式比一行高時，每一行要加多高（上下各加這麼多），才放得下。
/// 一整段的每個項目（字和公式）都用同樣的行高，行內的字才不會因為某個項目比較高而錯開。
fn math_overhang(ui: &egui::Ui, spans: &[Span], em: f32, line_height: f32) -> f32 {
    let color = ui.visuals().text_color();
    let ascent = text_ascent(ui, em, line_height);
    let mut extra = 0.0_f32;
    for s in spans.iter().filter(|s| s.math) {
        if let Ok(image) = crate::math::render(ui.ctx(), &s.text, false, em, color) {
            let above = image.baseline - ascent;
            let below = (image.size.y - image.baseline) - (line_height - ascent);
            extra = extra.max(above).max(below);
        }
    }
    extra.max(0.0)
}

/// 行內公式往上提的量（字級的幾倍）。
const MATH_LIFT: f32 = 0.1;

/// 行內數學式（`$…$`）：圖放進一行文字裡，基線對齊旁邊的字。
/// `size` 是這段文字的字級（標題有自己的），`line_height` 是這一段統一的行高。
fn inline_math(ui: &mut egui::Ui, tex: &str, size: Option<f32>, line_height: f32) {
    let em = size.unwrap_or_else(|| egui::TextStyle::Body.resolve(ui.style()).size);
    let color = ui.visuals().text_color();
    let image = match crate::math::render(ui.ctx(), tex, false, em, color) {
        Ok(image) => image,
        Err(message) => {
            // 畫不出來：照原文顯示（紅字），滑過去看原因
            let shown = ui.label(RichText::new(format!("${tex}$")).color(ui.visuals().error_fg_color));
            shown.on_hover_text(message.to_string());
            take_hits(ui, tex);
            return;
        }
    };
    let hit = !take_hits(ui, tex).is_empty();
    ui.add_space(2.0);
    // 項目的高度就是行高：和旁邊的字一樣高，排版時才會上緣對齊，基線位置因此是已知的
    let (rect, response) = ui.allocate_exact_size(
        egui::vec2(image.size.x, line_height),
        egui::Sense::click(),
    );
    // 實測比旁邊的字低一些（字型的上緣留白隨字級放大）：整體往上提
    let baseline_y = rect.top() + text_ascent(ui, em, line_height) - MATH_LIFT * em;
    let image_rect = egui::emath::GuiRounding::round_to_pixels(
        egui::Rect::from_min_size(egui::pos2(rect.left(), baseline_y - image.baseline), image.size),
        ui.pixels_per_point(),
    );
    if hit {
        ui.painter().rect_filled(image_rect.expand(1.0), 3.0, HIGHLIGHT);
    }
    paint_math(ui.painter(), &image, image_rect);
    math_menu(ui, image_rect, &response, tex, false);
    ui.add_space(2.0);
}
/// 把公式的圖畫在 rect。和一般圖片一樣用「帶貼圖的矩形」畫（不是直接丟網格）。
fn paint_math(painter: &egui::Painter, image: &crate::math::MathImage, rect: egui::Rect) {
    painter.add(egui::epaint::RectShape::filled(rect, egui::CornerRadius::ZERO, egui::Color32::WHITE).with_texture(image.texture.id(), image.uv));
}

/// 圖（Mermaid／DOT）的複製功能：滑鼠移到圖上時右上角出現複製按鈕，按一下展開清單，
/// 讓人看得出可以複製（右鍵仍然開得了同一份清單）。清單開著的時候按鈕一直留著。
fn diagram_menu(ui: &mut egui::Ui, rect: egui::Rect, response: &egui::Response, lang: &str, text: &str) {
    let copy_items = |ui: &mut egui::Ui| {
        if ui.button(if lang.eq_ignore_ascii_case("mermaid") { t("複製 Mermaid 原始碼") } else { t("複製 DOT 原始碼") }).clicked() {
            ui.ctx().copy_text(text.to_owned());
            ui.close();
        }
        if ui.button(t("複製文字")).clicked() {
            if let Some(plain) = crate::mermaid::plain_text(&diagram_source(lang, text)) {
                ui.ctx().copy_text(plain);
            }
            ui.close();
        }
        if ui.button(t("複製圖片")).clicked() {
            if let Some(image) = crate::mermaid::clipboard_image(&diagram_source(lang, text)) {
                ui.ctx().copy_image(image);
            }
            ui.close();
        }
        if ui.button(t("複製 SVG")).clicked() {
            if let Some(svg) = crate::mermaid::svg_text(&diagram_source(lang, text)) {
                ui.ctx().copy_text(svg);
            }
            ui.close();
        }
    };
    let save_items = |ui: &mut egui::Ui| {
        if ui.button(t("另存為 SVG…")).clicked() {
            ui.close();
            if let Some(svg) = crate::mermaid::svg_text(&diagram_source(lang, text)) {
                save_as(t("另存為 SVG"), "diagram.svg", t("SVG 圖檔"), "svg", svg.as_bytes());
            }
        }
        if ui.button(t("另存為 PNG…")).clicked() {
            ui.close();
            if let Some(png) = crate::mermaid::clipboard_image(&diagram_source(lang, text)).and_then(|i| png_bytes(&i)) {
                save_as(t("另存為 PNG"), "diagram.png", t("PNG 圖檔"), "png", &png);
            }
        }
    };
    // 右鍵：同一份清單，複製和另存放在一起
    response.context_menu(|ui| {
        copy_items(ui);
        ui.separator();
        save_items(ui);
    });
    // 圖的右上角並排兩個按鈕：左邊複製、右邊另存
    let (copy, save) = corner_buttons(ui, rect);
    hover_buttons(
        ui,
        rect,
        response.id,
        [
            HoverButton { key: "copy", rect: copy, icon: Button::Copy, tip: t("複製這張圖（原始碼、文字、圖片、SVG）") },
            HoverButton { key: "save", rect: save, icon: Button::Save, tip: t("另存這張圖（SVG、PNG 檔）") },
        ],
        [&copy_items, &save_items],
    );
}

/// 獨立 SVG 圖的複製與另存按鈕，外觀和圖表相同。`rect` 是圖畫出來的範圍；
/// `image` 把圖畫成點陣（可以有透明部分），按下複製圖片或另存 PNG 時才呼叫。
pub fn svg_menu(
    ui: &mut egui::Ui,
    rect: egui::Rect,
    response: &egui::Response,
    source: &str,
    image: &dyn Fn() -> Option<egui::ColorImage>,
) {
    let copy_items = |ui: &mut egui::Ui| {
        if ui.button(t("複製 SVG")).clicked() {
            ui.ctx().copy_text(source.to_owned());
            ui.close();
        }
        if ui.button(t("複製圖片")).clicked() {
            if let Some(image) = image() {
                // 剪貼簿的圖鋪白底，貼到不支援透明的程式才不會變成黑的
                ui.ctx().copy_image(on_white(image));
            }
            ui.close();
        }
    };
    let save_items = |ui: &mut egui::Ui| {
        if ui.button(t("另存為 SVG…")).clicked() {
            ui.close();
            save_as(t("另存為 SVG"), "image.svg", t("SVG 圖檔"), "svg", source.as_bytes());
        }
        if ui.button(t("另存為 PNG…")).clicked() {
            ui.close();
            if let Some(png) = image().and_then(|i| png_bytes(&i)) {
                save_as(t("另存為 PNG"), "image.png", t("PNG 圖檔"), "png", &png);
            }
        }
    };
    response.context_menu(|ui| {
        copy_items(ui);
        ui.separator();
        save_items(ui);
    });
    let (copy, save) = corner_buttons(ui, rect);
    hover_buttons(
        ui,
        rect,
        response.id,
        [
            HoverButton { key: "copy", rect: copy, icon: Button::Copy, tip: t("複製這張圖（圖片、SVG）") },
            HoverButton { key: "save", rect: save, icon: Button::Save, tip: t("另存這張圖（SVG、PNG 檔）") },
        ],
        [&copy_items, &save_items],
    );
}

/// 把有透明部分的圖疊到白底上。
fn on_white(image: egui::ColorImage) -> egui::ColorImage {
    let pixels = image
        .pixels()
        .iter()
        .map(|pixel| {
            let rest = 255 - pixel.a();
            let [r, g, b, _] = pixel.to_array().map(|c| c.saturating_add(rest));
            egui::Color32::from_rgb(r, g, b)
        })
        .collect();
    egui::ColorImage::new(image.resolution(), pixels)
}

/// 圖上的按鈕邊長與兩顆按鈕的間距。
const BUTTON_SIZE: f32 = 22.0;
const BUTTON_GAP: f32 = 4.0;

/// 按鈕外面那個半透明圓角框，比按鈕多出來的一圈。
const BUTTON_FRAME_PAD: f32 = 3.0;

/// 兩顆按鈕（左邊複製、右邊另存）的位置，圖、獨立公式、行內公式都用同一個規則：
/// - 右邊放得下：貼在 `rect`（圖或公式）的右上角外側，稍微往上提，跳出那一行；
/// - 右邊放不下（圖和窗格一樣寬，或被捲動切掉一截）：放在右上角的正上方，靠右對齊，整個框在圖外面；
/// - 上面也放不下（圖在最頂端）：放進看得到的範圍裡，才不會被裁掉。
fn corner_buttons(ui: &egui::Ui, rect: egui::Rect) -> (egui::Rect, egui::Rect) {
    let copy = egui::Rect::from_min_size(
        button_origin(rect, ui.clip_rect()),
        egui::Vec2::splat(BUTTON_SIZE),
    );
    (copy, copy.translate(egui::vec2(BUTTON_SIZE + BUTTON_GAP, 0.0)))
}

/// `corner_buttons` 左邊那顆的左上角；`clip` 是看得到的範圍。
fn button_origin(rect: egui::Rect, clip: egui::Rect) -> egui::Pos2 {
    let width = 2.0 * BUTTON_SIZE + BUTTON_GAP;
    let outside_x = rect.right() + 2.0 + BUTTON_FRAME_PAD;
    let limit = clip.right() - 4.0 - BUTTON_FRAME_PAD;
    let top = clip.top() + BUTTON_FRAME_PAD;
    if outside_x + width <= limit {
        let y = rect.top() - BUTTON_SIZE - BUTTON_FRAME_PAD + 4.0;
        return egui::pos2(outside_x, y.max(top));
    }
    let x = rect.right().min(limit) - width;
    let above = rect.top() - BUTTON_SIZE - BUTTON_FRAME_PAD - 1.0;
    if above >= top {
        egui::pos2(x, above)
    } else {
        egui::pos2(x - 4.0, rect.top().max(clip.top()) + BUTTON_FRAME_PAD + 2.0)
    }
}

/// 滑鼠移到圖上才出現的一顆按鈕。
struct HoverButton<'a> {
    /// 記「清單開著」用的名字，同一張圖上的按鈕不能重複。
    key: &'static str,
    rect: egui::Rect,
    icon: Button,
    tip: &'a str,
}

/// 把像素圖編成 PNG 檔的內容。
fn png_bytes(image: &egui::ColorImage) -> Option<Vec<u8>> {
    let [w, h] = image.resolution();
    let raw: Vec<u8> = image.pixels().iter().flat_map(|p| p.to_srgba_unmultiplied()).collect();
    let buffer = image::RgbaImage::from_raw(w as u32, h as u32, raw)?;
    let mut out = Vec::new();
    buffer.write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png).ok()?;
    Some(out)
}

/// 跳出「另存新檔」交談窗，把內容寫進選的檔案。取消就什麼也不做；寫不進去時說明原因。
///
/// Linux 的交談窗由另一個程式顯示，`rfd` 只是等它的結果；在介面執行緒上等的話，視窗回不了系統的詢問，
/// 會被當成「沒有回應」。所以 Linux 在背景執行緒等，一次只開一個交談窗。
/// Windows 與 macOS 的交談窗自己會處理視窗事件（macOS 還規定要在主執行緒開），直接呼叫。
fn save_as(title: &str, default_name: &str, kind: &str, ext: &str, bytes: &[u8]) {
    #[cfg(target_os = "linux")]
    {
        use std::sync::atomic::{AtomicBool, Ordering};
        static OPEN: AtomicBool = AtomicBool::new(false);
        /// 交談窗關掉時（含 panic）讓下一個可以開。
        struct Closed;
        impl Drop for Closed {
            fn drop(&mut self) {
                OPEN.store(false, Ordering::SeqCst);
            }
        }
        if OPEN.swap(true, Ordering::SeqCst) {
            return;
        }
        let [title, default_name, kind, ext] = [title, default_name, kind, ext].map(str::to_owned);
        let bytes = bytes.to_vec();
        std::thread::spawn(move || {
            let _closed = Closed;
            save_as_blocking(&title, &default_name, &kind, &ext, &bytes);
        });
    }
    #[cfg(not(target_os = "linux"))]
    save_as_blocking(title, default_name, kind, ext, bytes);
}

fn save_as_blocking(title: &str, default_name: &str, kind: &str, ext: &str, bytes: &[u8]) {
    let Some(path) = rfd::FileDialog::new()
        .set_title(title)
        .set_file_name(default_name)
        .add_filter(kind, &[ext])
        .save_file()
    else {
        return;
    };
    if let Err(e) = std::fs::write(&path, bytes) {
        rfd::MessageDialog::new()
            .set_level(rfd::MessageLevel::Error)
            .set_title(title)
            .set_description(tf!("無法儲存檔案：{}", e))
            .set_buttons(rfd::MessageButtons::Ok)
            .show();
    }
}

/// 滑鼠移到 `rect`（內容的範圍）上時，畫出 `buttons`；每顆按一下展開自己的清單（`items` 依序對應）。
/// 按鈕的範圍也算在「滑鼠在上面」裡，所以按鈕在內容外面時，滑鼠移過去的路上它們不會消失；
/// 任何一份清單開著的時候，按鈕一直留著。
fn hover_buttons<const N: usize>(
    ui: &mut egui::Ui,
    rect: egui::Rect,
    id: egui::Id,
    buttons: [HoverButton; N],
    items: [&dyn Fn(&mut egui::Ui); N],
) {
    // 清單開著與否記在上一幀：按鈕要先畫出來才有 Response，所以只能看上一幀
    let open_key = |b: &HoverButton| id.with(("menu_open", b.key));
    let was_open = buttons
        .iter()
        .any(|b| ui.ctx().data(|d| d.get_temp::<bool>(open_key(b))).unwrap_or(false));
    let zone = rect.union(zone_of(&buttons));
    if !(was_open || ui.rect_contains_pointer(zone)) {
        return;
    }
    // 不透明的圓角框把按鈕包起來，底下的圖不會透出來和按鈕混在一起
    let frame = zone_of(&buttons).expand(BUTTON_FRAME_PAD);
    let visuals = ui.visuals();
    ui.painter().rect(
        frame,
        egui::CornerRadius::same(6),
        visuals.window_fill(),
        visuals.widgets.noninteractive.bg_stroke,
        egui::StrokeKind::Inside,
    );
    for (b, items) in buttons.iter().zip(items) {
        // 用 new_child 而不是 scope_builder：後者結束時會把按鈕占的空間算進版面，下面的內容會跟著往上跑
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(b.rect));
        let button = crate::host::button(&mut child, b.icon, b.tip);
        let open = egui::Popup::menu(&button)
            .close_behavior(egui::PopupCloseBehavior::CloseOnClick)
            .show(|ui| items(ui))
            .is_some();
        ui.ctx().data_mut(|d| d.insert_temp(open_key(b), open));
    }
}

/// 這幾顆按鈕合起來的範圍。
fn zone_of(buttons: &[HoverButton]) -> egui::Rect {
    buttons.iter().fold(egui::Rect::NOTHING, |zone, b| zone.union(b.rect))
}

/// 數學式的複製與另存功能：滑鼠移到公式上時出現按鈕，按一下展開清單（右鍵仍然開得了同一份）。
/// `shown` 是公式實際畫出來的範圍；按鈕放在它的右上角外側，不蓋住公式。
/// 匯出的 SVG 與圖片是黑字（圖片白底），不跟著預覽的深淺色；`display` 是獨立公式。
fn math_menu(ui: &mut egui::Ui, shown: egui::Rect, response: &egui::Response, tex: &str, display: bool) {
    let copy_items = |ui: &mut egui::Ui| {
        if ui.button(t("複製 LaTeX 原始碼")).clicked() {
            ui.ctx().copy_text(tex.to_owned());
            ui.close();
        }
        if ui.button(t("複製圖片")).clicked() {
            if let Ok(image) = crate::math::export_image(tex, display) {
                ui.ctx().copy_image(image);
            }
            ui.close();
        }
        if ui.button(t("複製 SVG")).clicked() {
            if let Ok(svg) = crate::math::export_svg(tex, display) {
                ui.ctx().copy_text(svg);
            }
            ui.close();
        }
    };
    let save_items = |ui: &mut egui::Ui| {
        if ui.button(t("另存為 SVG…")).clicked() {
            ui.close();
            if let Ok(svg) = crate::math::export_svg(tex, display) {
                save_as(t("另存為 SVG"), "formula.svg", t("SVG 圖檔"), "svg", svg.as_bytes());
            }
        }
        if ui.button(t("另存為 PNG…")).clicked() {
            ui.close();
            if let Some(png) = crate::math::export_image(tex, display).ok().and_then(|i| png_bytes(&i)) {
                save_as(t("另存為 PNG"), "formula.png", t("PNG 圖檔"), "png", &png);
            }
        }
    };
    response.context_menu(|ui| {
        copy_items(ui);
        ui.separator();
        save_items(ui);
    });
    // 按鈕的位置和圖相同（見 `corner_buttons`）：左邊複製、右邊另存
    let (copy, save) = corner_buttons(ui, shown);
    hover_buttons(
        ui,
        shown,
        response.id,
        [
            HoverButton { key: "copy", rect: copy, icon: Button::Copy, tip: t("複製這個公式（LaTeX、圖片、SVG）") },
            HoverButton { key: "save", rect: save, icon: Button::Save, tip: t("另存這個公式（SVG、PNG 檔）") },
        ],
        [&copy_items, &save_items],
    );
}

/// 表格儲存格裡行內程式碼的行高：和一般文字一樣高（垂直位置才不會偏），多一點點用來辨認。
fn cell_marker_lh(body_size: f32) -> f32 {
    body_size * LINE_SPACING + 0.5
}

/// 行內程式碼灰底的左右多出來的寬度與圓角。
const CHIP_PAD_X: f32 = 3.0;
const CHIP_RADIUS: f32 = 3.0;

/// 行內程式碼的灰底高度：字型本身高度再多一點點。
fn chip_height(font: &egui::FontId) -> f32 {
    font.size * 1.25
}

/// 把排好的一段文字裡的「行內程式碼」畫上圓角灰底。這些字的行高被設成 `marker_lh`
/// （和一般文字的行高差一點點），靠這個認出來；灰底高度是 `chip_h`，不會撐滿整個行距。
fn paint_chips(
    painter: &egui::Painter,
    origin: egui::Pos2,
    galley: &egui::Galley,
    marker_lh: f32,
    chip_h: f32,
    fill: egui::Color32,
) {
    for row in &galley.rows {
        let mut run: Option<egui::Rect> = None;
        let flush = |run: &mut Option<egui::Rect>| {
            if let Some(r) = run.take() {
                painter.rect_filled(r.expand2(egui::vec2(CHIP_PAD_X, 0.0)), CHIP_RADIUS, fill);
            }
        };
        for g in &row.glyphs {
            if (g.line_height - marker_lh).abs() < 0.01 {
                let full = g.logical_rect().translate(origin.to_vec2() + row.pos.to_vec2());
                // 字在行高範圍的上半部（多出來的行距加在下面），所以灰底要對著字本身置中，
                // 不是對著整個行高置中（否則會往下掉）
                let center = egui::pos2(full.center().x, full.top() + g.font_height / 2.0);
                let r = egui::Rect::from_center_size(center, egui::vec2(full.width(), chip_h));
                run = Some(run.map_or(r, |a| a.union(r)));
            } else {
                flush(&mut run);
            }
        }
        flush(&mut run);
    }
}

/// 強調色加透明度（0–255），用在表格的斑馬紋與引用的底色。
fn tint(color: egui::Color32, alpha: u8) -> egui::Color32 {
    egui::Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), alpha)
}

/// 行高是字級的幾倍。
const LINE_SPACING: f32 = 1.6;

/// front matter：欄位名稱用顏色加粗，值和內文一樣大小。
fn front_matter(ui: &mut egui::Ui, fields: &[(String, String)]) {
    let colors = crate::host::syntax_colors(ui.ctx(), ui.visuals().dark_mode);
    let key_color = colors[egui_kit_syntax::Kind::Keyword as usize];
    let fill = ui.visuals().faint_bg_color;
    let body = egui::TextStyle::Body.resolve(ui.style());
    let line_height = body.size * LINE_SPACING;
    egui::Frame::new()
        .fill(fill)
        .corner_radius(4)
        .inner_margin(8)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            for (key, value) in fields {
                let mut job = egui::text::LayoutJob::default();
                job.wrap.max_width = ui.available_width();
                let text_color = ui.visuals().text_color();
                if !key.is_empty() {
                    job.append(
                        &format!("{key}:"),
                        0.0,
                        egui::TextFormat {
                            font_id: body.clone(),
                            color: key_color,
                            line_height: Some(line_height),
                            ..Default::default()
                        },
                    );
                }
                if !value.is_empty() {
                    let lead = if key.is_empty() { "" } else { " " };
                    job.append(
                        &format!("{lead}{value}"),
                        0.0,
                        egui::TextFormat {
                            font_id: body.clone(),
                            color: text_color,
                            line_height: Some(line_height),
                            ..Default::default()
                        },
                    );
                }
                ui.add(egui::Label::new(job));
            }
        });
    ui.add_space(10.0);
}

/// 預覽裡的等寬字型：大小依「內文」的字級換算（`scale` 倍），不用編輯器的字級——
/// 使用者把編輯器字級調大時，預覽裡的程式碼才不會比旁邊的內文大一截。
/// 依內文大小縮放的等寬字型。
pub fn mono_font(ui: &egui::Ui, scale: f32) -> egui::FontId {
    egui::FontId::monospace(egui::TextStyle::Body.resolve(ui.style()).size * scale)
}

/// `<kbd>` 的文字：畫成一顆按鍵（小圓角框加淡底、等寬字）。
fn key_cap(ui: &mut egui::Ui, text: &str) {
    let (fill, stroke) = {
        let v = ui.visuals();
        (
            v.code.bg_color,
            egui::Stroke::new(1.0, v.widgets.noninteractive.bg_stroke.color),
        )
    };
    ui.add_space(2.0);
    egui::Frame::new()
        .fill(fill)
        .stroke(stroke)
        .corner_radius(4)
        .inner_margin(egui::Margin {
            left: 5,
            right: 5,
            top: 1,
            bottom: 1,
        })
        .show(ui, |ui| {
            let mono = mono_font(ui, 0.8);
            ui.add(
                egui::Label::new(RichText::new(text).font(mono))
                    .wrap_mode(egui::TextWrapMode::Extend),
            );
        });
    ui.add_space(2.0);
}

/// 表格儲存格的內容：全部串成一段排版文字，可以在指定的寬度裡自動換行
/// （連結只畫成連結的顏色，儲存格裡不能點）。
fn cell_job(ui: &egui::Ui, spans: &[Span], bold: bool, width: f32) -> egui::text::LayoutJob {
    use egui::text::{LayoutJob, TextFormat};
    let (text_color, strong, link_color) = {
        let v = ui.visuals();
        (v.text_color(), v.strong_text_color(), v.hyperlink_color)
    };
    let body = egui::TextStyle::Body.resolve(ui.style());
    let mono = mono_font(ui, 0.9);
    let mut job = LayoutJob::default();
    job.wrap.max_width = width;
    for s in spans {
        let mut format = TextFormat {
            font_id: if s.code || s.kbd {
                mono.clone()
            } else {
                body.clone()
            },
            color: if bold || s.bold { strong } else { text_color },
            italics: s.italic,
            line_height: Some(if s.code || s.kbd {
                cell_marker_lh(body.size)
            } else {
                body.size * LINE_SPACING
            }),
            ..Default::default()
        };
        if s.strike {
            format.strikethrough = egui::Stroke::new(1.0, format.color);
        }
        if s.link.is_some() {
            // 底線由 `paint_link_underlines` 畫（egui 的底線在中英夾雜時會高低不齊）
            format.color = link_color;
        }
        if s.math {
            job.append(&format!("${}$", s.text), 0.0, format);
        } else {
            job.append(&s.text, 0.0, format);
        }
    }
    job
}

/// 一個儲存格裡目前這一筆的字元範圍（`cell_job` 排出來的整段文字裡的位置；行內公式前後多了兩個 `$`）。
fn cell_hits(ui: &egui::Ui, spans: &[Span]) -> Vec<std::ops::Range<usize>> {
    let mut out = Vec::new();
    let mut offset = 0;
    for (si, s) in spans.iter().enumerate() {
        let lead = usize::from(s.math);
        for r in to_char_ranges(&s.text, &take_hits(ui, &s.text)) {
            out.push(offset + lead + r.start..offset + lead + r.end);
        }
        if let Some(url) = &s.link {
            let prev = si.checked_sub(1).and_then(|p| spans[p].link.as_deref());
            if link_is_target(ui, prev != Some(url.as_str())) {
                out.push(offset..offset + s.text.chars().count());
            }
        }
        offset += s.text.chars().count() + 2 * lead;
    }
    out
}

/// Markdown 表格。每一欄的寬度依內容決定（放得下就不換行），整張表放不下才把比較寬的欄按比例縮窄，
/// 超過的部分換行；再放不下就左右捲動。
/// 表格左右留白：底色塊的邊緣不貼著文字。
const SIDE_PAD: f32 = 8.0;

/// 實際畫出的表格寬度比「欄寬總和」多出（或少掉）多少：欄寬含留白 `pad`，
/// 畫的時候扣掉它，再加上欄距與左右兩側的留白。
fn drawn_extra(columns: usize, spacing: f32, pad: f32) -> f32 {
    spacing * (columns as f32 - 1.0) + 2.0 * SIDE_PAD - pad * columns as f32
}

/// 欄寬總和不到 `target` 時，多出來的寬度依各欄的比例分配。
fn stretch(widths: &mut [f32], target: f32) {
    let sum: f32 = widths.iter().sum();
    if sum > 0.0 && sum < target {
        for w in widths {
            *w *= target / sum;
        }
    }
}

fn md_table(
    ui: &mut egui::Ui,
    header: &[Vec<Span>],
    rows: &[Vec<Vec<Span>>],
    align: &[egui::Align],
    depth: usize,
    index: usize,
    base_dir: Option<&Path>,
) {
    let columns = rows
        .iter()
        .map(Vec::len)
        .max()
        .unwrap_or(0)
        .max(header.len());
    if columns == 0 {
        return;
    }
    const PAD: f32 = 12.0;
    const MIN_COL: f32 = 64.0;
    let spacing = 16.0;
    // 每欄單行的寬度（取該欄所有儲存格最寬的）
    let font = egui::TextStyle::Body.resolve(ui.style());
    let natural_of = |ui: &egui::Ui, cell: &[Span]| -> f32 {
        let text: String = cell
            .iter()
            .filter(|s| !s.math)
            .map(|s| s.text.replace('\n', " "))
            .collect();
        // 數學式佔的寬度：畫出來的圖的寬度
        let text_color = ui.visuals().text_color();
        let formulas: f32 = cell
            .iter()
            .filter(|s| s.math)
            .filter_map(|s| crate::math::render(ui.ctx(), &s.text, false, font.size, text_color).ok())
            .map(|m| m.size.x + 4.0)
            .sum();
        // 圖片佔的寬度：有寫 width 就用它，沒寫就讀圖片檔頭的真實寬度
        let images: f32 = cell
            .iter()
            .filter_map(|s| s.image.as_ref())
            .map(|i| estimated_width(ui, i, base_dir) + 4.0)
            .sum();
        ui.painter()
            .layout_no_wrap(text, font.clone(), egui::Color32::WHITE)
            .size()
            .x
            + images
            + formulas
    };
    let mut widths: Vec<f32> = (0..columns)
        .map(|c| {
            let h = header.get(c).map_or(0.0, |cell| natural_of(ui, cell));
            let r = rows
                .iter()
                .filter_map(|row| row.get(c))
                .map(|cell| natural_of(ui, cell))
                .fold(0.0, f32::max);
            h.max(r) + PAD
        })
        .collect();
    let available = ui.available_width();
    let total = widths.iter().sum::<f32>() + spacing * (columns as f32 - 1.0);
    if total > available {
        // 只縮比最小欄寬還寬的部分，窄的欄（編號、短文字）保持原樣
        let excess: f32 = widths.iter().map(|w| (w - MIN_COL).max(0.0)).sum();
        let keep = if excess > 0.0 {
            (1.0 - (total - available) / excess).max(0.0)
        } else {
            1.0
        };
        for w in &mut widths {
            if *w > MIN_COL {
                *w = MIN_COL + (*w - MIN_COL) * keep;
            }
        }
    }
    stretch(&mut widths, available - drawn_extra(columns, spacing, PAD));
    // 每個儲存格的內容寬度（欄寬扣掉留白）與它在列裡的 x 位置：位置由欄寬算好，和內容無關，
    // 所以某個儲存格的內容再怎麼超出，也不會把同一列後面的欄位擠歪，各列的欄位永遠對齊
    let cell_widths: Vec<f32> = widths.iter().map(|w| w - PAD).collect();
    let mut cell_x = Vec::with_capacity(columns);
    let mut x = 0.0;
    for cw in &cell_widths {
        cell_x.push(x);
        x += cw + spacing;
    }
    let row_width = cell_widths.iter().sum::<f32>() + spacing * (columns as f32 - 1.0);
    // 斑馬紋要和行內程式碼的灰底分得出來：用強調色（連結色）加很淡的透明度，帶一點色調而不是灰
    let stripe = tint(ui.visuals().hyperlink_color, 22);
    // 表頭用明顯較深的底色，和下面的斑馬紋分得出來（斑馬紋從第二列開始，表頭下面的第一列不上色）
    let header_fill = tint(ui.visuals().hyperlink_color, 70);
    let code_bg = ui.visuals().code.bg_color;
    egui::ScrollArea::horizontal()
        .id_salt(ui.scope_id().with(("md_table_scroll", depth, index)))
        .auto_shrink([false, true])
        .show(ui, |ui| {
            // 一列：每個儲存格放在固定的位置、固定的寬度、頂端對齊，列高就是最高的那一格；
            // 底色（斑馬紋）等排完才知道高度，事後補畫
            let draw_row = |ui: &mut egui::Ui, cells: &[&[Span]], row_id: usize, bold: bool, fill: Option<egui::Color32>| {
                let origin = ui.cursor().min;
                let background = ui.painter().add(egui::Shape::Noop);
                let mut height = 18.0_f32;
                // 儲存格內容上下留白：格線不會貼著字
                const CELL_PAD_Y: f32 = 4.0;
                // 左右留白：底色塊的邊緣不貼著文字
                for (c, cw) in cell_widths.iter().enumerate() {
                    let cell = cells.get(c).copied().unwrap_or(&[]);
                    let top_left = egui::pos2(origin.x + SIDE_PAD + cell_x[c], origin.y + CELL_PAD_Y);
                    let halign = align.get(c).copied().unwrap_or(egui::Align::Min);
                    // 靠中、靠右時，內容的基準點在欄寬中間或右緣
                    let factor = halign.to_factor();
                    if cell.iter().any(|s| s.image.is_some() || s.math) {
                        // 有圖片的儲存格：用行內的排法（圖與字接在一起、放不下就換行），寬度固定
                        // 行內排版一律從左邊排起：靠中、靠右靠整段往右移
                        let shift = (*cw - natural_of(ui, cell)).max(0.0) * factor;
                        let rect = egui::Rect::from_min_size(
                            top_left + egui::vec2(shift, 0.0),
                            egui::vec2(*cw - shift, 10_000.0),
                        );
                        let mut child = ui.new_child(
                            egui::UiBuilder::new()
                                .max_rect(rect)
                                .layout(egui::Layout::top_down(egui::Align::Min)),
                        );
                        inline(&mut child, cell, None, bold, base_dir);
                        height = height.max(child.min_rect().height());
                    } else {
                        // 自己排好字（指定換行寬度）再畫在固定的位置：不靠標籤自己決定換行的位置
                        let mut job = cell_job(ui, cell, bold, *cw);
                        job.halign = halign;
                        let galley = ui.painter().layout_job(job);
                        let top_left = top_left + egui::vec2(*cw * factor, 0.0);
                        height = height.max(galley.size().y);
                        let body_size = egui::TextStyle::Body.resolve(ui.style()).size;
                        let chip_h = chip_height(&mono_font(ui, 0.9));
                        paint_chips(ui.painter(), top_left, &galley, cell_marker_lh(body_size), chip_h, code_bg);
                        paint_highlights(ui.painter(), top_left, &galley, &cell_hits(ui, cell));
                        let runs = paint_link_underlines(ui.painter(), top_left, &galley, ui.visuals().hyperlink_color, cell);
                        for (k, (rect, span)) in runs.into_iter().enumerate() {
                            if let Some(url) = &cell[span].link {
                                let id = ui.scope_id().with(("md_cell_link", depth, index, row_id, c, k));
                                let response = ui.interact(rect, id, egui::Sense::click());
                                handle_link(ui, response, url, base_dir);
                            }
                        }
                        ui.painter().galley(top_left, galley, egui::Color32::WHITE);
                    }
                }
                let (row_rect, _) = ui.allocate_exact_size(
                    egui::vec2(row_width + 2.0 * SIDE_PAD, height + 2.0 * CELL_PAD_Y),
                    egui::Sense::hover(),
                );
                // 欄與欄之間的短直線：每一列各畫各的、上下不相連（橫向已經有斑馬紋區分）
                let line = ui.visuals().widgets.noninteractive.bg_stroke.color.gamma_multiply(0.7);
                for x in cell_x.iter().skip(1) {
                    let x = row_rect.left() + SIDE_PAD + x - spacing / 2.0;
                    ui.painter().line_segment(
                        [egui::pos2(x, row_rect.top() + 3.0), egui::pos2(x, row_rect.bottom() - 3.0)],
                        egui::Stroke::new(1.0, line),
                    );
                }
                if let Some(fill) = fill {
                    ui.painter().set(
                        background,
                        egui::Shape::rect_filled(
                            row_rect.expand2(egui::vec2(0.0, 2.0)),
                            3.0,
                            fill,
                        ),
                    );
                }
            };
            let head: Vec<&[Span]> = header.iter().map(Vec::as_slice).collect();
            draw_row(ui, &head, 0, true, Some(header_fill));
            for (n, row) in rows.iter().enumerate() {
                let cells: Vec<&[Span]> = row.iter().map(Vec::as_slice).collect();
                draw_row(ui, &cells, n + 1, false, (n % 2 == 1).then_some(stripe));
            }
        });
}

/// 連結點下去要做什麼。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LinkTarget {
    /// 網址、信箱等：交給預設的瀏覽器（或作業系統對應的程式）。
    Browser,
    /// 本機的檔案或資料夾：在編輯器開啟。
    File(PathBuf),
    /// 同一份文件裡的段落（`#標題`）。
    Anchor,
}

fn anchor_click_id() -> egui::Id {
    egui::Id::unique("preview_anchor_click")
}

/// 標題的錨點名稱（比照 GitHub）：轉小寫，空白變成 -，只留文字、數字、-、_。
/// 連續的 - 併成一個、頭尾的去掉，所以 1.-標題 與 1--標題 都對得上。
fn heading_slug(text: &str) -> String {
    let mut out = String::new();
    for c in text.to_lowercase().chars() {
        if c.is_alphanumeric() || c == '_' {
            out.push(c);
        } else if (c == '-' || c.is_whitespace())
            && !out.ends_with('-') {
                out.push('-');
            }
    }
    out.trim_matches('-').to_owned()
}

fn content_top_id() -> egui::Id {
    egui::Id::unique("preview_md_content_top")
}

fn heading_anchors_id() -> egui::Id {
    egui::Id::unique("preview_heading_anchors")
}

/// 這一幀畫出來的標題：（錨點名稱, 位置）。位置是畫面座標的 y，`show` 再換成從內容頂端算起的距離。
#[derive(Clone, Default)]
struct HeadingAnchors(Vec<(String, f32)>);

/// 記下一個標題的位置（引用、清單裡的標題也算）。
fn note_heading(ui: &egui::Ui, spans: &[Span], y: f32) {
    let text: String = spans.iter().filter(|s| s.image.is_none()).map(|s| s.text.as_str()).collect();
    let slug = heading_slug(&text);
    ui.ctx().data_mut(|d| d.get_temp_mut_or_default::<HeadingAnchors>(heading_anchors_id()).0.push((slug, y)));
}

/// 連結（`#錨點`）指到的標題位置；同名的標題依序是 `名稱`、`名稱-1`、`名稱-2`…
fn find_heading(anchors: &[(String, f32)], url: &str) -> Option<f32> {
    let wanted = heading_slug(&percent_decode(url.trim().trim_start_matches('#')));
    let mut seen: std::collections::HashMap<&str, usize> = std::collections::HashMap::new();
    for (slug, y) in anchors {
        let n = seen.entry(slug.as_str()).or_insert(0);
        let unique = if *n == 0 { slug.clone() } else { format!("{slug}-{n}") };
        *n += 1;
        if unique == wanted {
            return Some(*y);
        }
    }
    None
}

/// 連結的互動：游標、提示，以及點下去要做什麼（網址交給瀏覽器、本機檔案與文件內的連結交給預覽窗格處理）。
fn handle_link(ui: &egui::Ui, link: egui::Response, url: &str, base_dir: Option<&Path>) {
    let target = classify_link(url, base_dir);
    let link = link.on_hover_cursor(egui::CursorIcon::PointingHand);
    let link = match &target {
        LinkTarget::Browser => link.on_hover_text(url),
        LinkTarget::File(path) => link.on_hover_text(path.display().to_string()),
        LinkTarget::Anchor => link,
    };
    match target {
        LinkTarget::Browser => {
            if link.clicked() || link.middle_clicked() {
                crate::host::open_url(ui.ctx(), url);
            }
        }
        LinkTarget::File(_) => {
            if link.clicked() {
                ui.ctx().data_mut(|d| d.insert_temp(link_click_id(), url.to_owned()));
            }
        }
        LinkTarget::Anchor => {
            if link.clicked() {
                ui.ctx().data_mut(|d| d.insert_temp(anchor_click_id(), url.to_owned()));
            }
        }
    }
}
fn link_click_id() -> egui::Id {
    egui::Id::unique("preview_link_click")
}

/// 這一幀有沒有點到「要在編輯器開啟的」連結；有的話回傳連結文字，並清掉記錄。
pub fn take_clicked_link(ctx: &egui::Context) -> Option<String> {
    ctx.data_mut(|d| d.remove_temp::<String>(link_click_id()))
}

/// 百分號編碼還原（`%20` → 空白、`%E4%B8%AD` → 中）。
fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = |b: u8| (b as char).to_digit(16);
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && hex(bytes[i + 1]).is_some()
            && hex(bytes[i + 2]).is_some()
        {
            out.push((hex(bytes[i + 1]).unwrap() * 16 + hex(bytes[i + 2]).unwrap()) as u8);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// 判斷連結點下去該做什麼：`http`、`https`、`mailto` 與其他有協定的連結交給瀏覽器；`file://`、
/// 絕對路徑與相對路徑（以文件所在資料夾為準，去掉 `#段落` 與 `?查詢`）是本機檔案；只有 `#段落` 的是文件內的連結。
pub fn classify_link(url: &str, base_dir: Option<&Path>) -> LinkTarget {
    let url = url.trim();
    if url.is_empty() || url.starts_with('#') {
        return LinkTarget::Anchor;
    }
    let lower = url.to_ascii_lowercase();
    let path_text = if let Some(rest) = lower.strip_prefix("file://") {
        // file:///C:/a/b.txt → C:/a/b.txt；file:///home/a → /home/a；file://host/share 不處理（當成本機路徑的一部分）
        let rest = &url[url.len() - rest.len()..];
        let rest = rest
            .strip_prefix('/')
            .filter(|r| r.chars().nth(1) == Some(':'))
            .unwrap_or(rest);
        rest.to_owned()
    } else {
        // 協定：兩個以上的字母加冒號（排除 Windows 的磁碟機代號 C:\ 或 C:/）
        let scheme_len = url.find(':').filter(|&i| {
            i >= 2
                && url[..i]
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '.' | '-'))
        });
        if scheme_len.is_some() {
            return LinkTarget::Browser;
        }
        url.to_owned()
    };
    let without_extras = path_text.split(['#', '?']).next().unwrap_or("");
    if without_extras.is_empty() {
        return LinkTarget::Anchor;
    }
    let p = PathBuf::from(percent_decode(without_extras));
    LinkTarget::File(if p.is_absolute() {
        p
    } else {
        base_dir.map(|d| d.join(&p)).unwrap_or(p)
    })
}
/// 圖片在檔案系統上的位置：相對路徑以文件所在資料夾為準；遠端網址（`http(s)`、`data:`）不讀，回傳 `None`。
fn local_path(url: &str, base_dir: Option<&Path>) -> Option<PathBuf> {
    let lower = url.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") || lower.starts_with("data:") {
        return None;
    }
    let p = PathBuf::from(url.replace("%20", " "));
    Some(if p.is_absolute() {
        p
    } else {
        base_dir.map(|d| d.join(&p)).unwrap_or(p)
    })
}

/// 圖片檔的像素寬度（只讀檔頭，結果快取；SVG 等讀不出來的回傳 `None`）。
fn pixel_width(ctx: &egui::Context, path: &Path) -> Option<f32> {
    if !crate::host::can_read(path) {
        return None;
    }
    let key = egui::Id::unique(("preview_image_width", path.to_path_buf()));
    if let Some(cached) = ctx.data(|d| d.get_temp::<Option<u32>>(key)) {
        return cached.map(|w| w as f32);
    }
    let width = image::ImageReader::open(path)
        .ok()
        .and_then(|r| r.with_guessed_format().ok())
        .and_then(|r| r.into_dimensions().ok())
        .map(|(w, _)| w);
    ctx.data_mut(|d| d.insert_temp(key, width));
    width.map(|w| w as f32)
}

/// 估計一張圖放進表格欄位時佔多寬（用來決定欄寬）：`<img>` 有寫 `width` 就用它，
/// 否則用圖片檔真實的寬度（最多 240），讀不到的先當 64。
fn estimated_width(ui: &egui::Ui, img: &SpanImage, base_dir: Option<&Path>) -> f32 {
    if let Some(w) = img.width {
        return w;
    }
    let path = local_path(img.url_for(ui.visuals().dark_mode), base_dir);
    path.and_then(|p| pixel_width(ui.ctx(), &p))
        .map_or(64.0, |w| w.min(240.0))
}

/// 畫一張圖片（獨立成段的或行內的）。只讀本機檔案（相對路徑以文件所在資料夾為準），不連網路；
/// `<picture>` 依目前是深色還是淺色主題挑圖（和 GitHub 一樣）；`<img>` 的 `width`／`height` 有寫就照著縮放
///（常見的 24 像素圖示），沒寫就用原本的大小。**最寬不會超過所在的版面寬度**（表格儲存格裡就是欄寬）：
/// 圖片比儲存格寬的話，那一列後面的欄位會被擠歪，各列的欄位就對不齊。讀不到的圖顯示成「[圖片] 說明」。
fn show_image(ui: &mut egui::Ui, img: &SpanImage, base_dir: Option<&Path>, block: bool) {
    let url = img.url_for(ui.visuals().dark_mode);
    let uri = local_path(url, base_dir).and_then(|p| include_file(ui.ctx(), &p));
    match uri {
        Some(uri) => {
            // 行內圖片不能用 available_width（那是這一行剩下的寬度，接近行尾時很小），要用整個版面的寬度
            let avail = if block {
                ui.available_width()
            } else {
                ui.max_rect().width()
            }
            .max(8.0);
            ui.add(sized_image(egui::Image::new(uri), img.width, img.height, avail));
        }
        None => {
            let label = if img.alt.is_empty() {
                url
            } else {
                img.alt.as_str()
            };
            ui.label(RichText::new(tf!("[圖片] {}", label)).weak());
        }
    }
}

/// 決定圖片畫多大，見 [`show_image`]。
///
/// 每一種情況都要自己指定大小，不能用 egui 預設的「放進剩下的空間」：文件比窗格長時，
/// 第一個畫面以下的可用高度是 0，圖片會縮成看不見。
fn sized_image(image: egui::Image<'_>, width: Option<f32>, height: Option<f32>, avail: f32) -> egui::Image<'_> {
    match (width, height) {
        (Some(w), Some(h)) => {
            let k = (avail / w).min(1.0);
            image.fit_to_exact_size(egui::vec2(w * k, h * k))
        }
        (Some(w), None) => image.fit_to_exact_size(egui::vec2(w.min(avail), 4096.0)),
        (None, Some(h)) => image.fit_to_exact_size(egui::vec2(avail.min(4096.0), h)),
        (None, None) => image.fit_to_original_size(1.0).max_size(egui::vec2(avail, 480.0)),
    }
}

/// 把本機圖片檔讀進 egui 的圖片快取（只讀一次），回傳可以給 `Image` 用的位址。
fn include_file(ctx: &egui::Context, path: &Path) -> Option<String> {
    if !crate::host::can_read(path) {
        return None;
    }
    let uri = format!(
        "bytes://preview-file/{}",
        path.to_string_lossy().replace('\\', "/")
    );
    let flag = egui::Id::unique(("preview_file_loaded", &uri));
    if ctx.data(|d| d.get_temp::<bool>(flag)).is_none() {
        let meta = std::fs::metadata(path).ok()?;
        if !meta.is_file() || meta.len() > MAX_IMAGE_BYTES {
            return None;
        }
        let bytes = std::fs::read(path).ok()?;
        ctx.include_bytes(uri.clone(), bytes);
        ctx.data_mut(|d| d.insert_temp(flag, true));
    }
    Some(uri)
}

fn code_block(ui: &mut egui::Ui, lang: &str, text: &str) {
    let fill = ui.visuals().code.bg_color;
    let language = fence_language(lang);
    egui::Frame::new()
        .fill(fill)
        .corner_radius(4)
        .inner_margin(8)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            let mono = mono_font(ui, 0.9);
            let plain = ui.visuals().text_color();
            let hits = to_char_ranges(text, &take_hits(ui, text));
            // 有要標的才自己畫（要先畫底色）；平常用標籤，才選得到字、複製得到
            let show = |ui: &mut egui::Ui, label: egui::Label| {
                if hits.is_empty() {
                    ui.add(label);
                } else {
                    let (pos, galley, response) = label.layout_in_ui(ui);
                    if ui.is_rect_visible(response.rect) {
                        paint_highlights(ui.painter(), pos, &galley, &hits);
                        ui.painter().galley(pos, galley, plain);
                    }
                }
            };
            match language {
                Some(language) => {
                    let colors = crate::host::syntax_colors(ui.ctx(), ui.visuals().dark_mode);
                    let job = highlighted_job(language, text, &mono, plain, &colors);
                    show(ui, egui::Label::new(job));
                }
                None => show(ui, egui::Label::new(RichText::new(text).font(mono))),
            }
        });
    ui.add_space(6.0);
}

/// 圍欄標的語言名稱 → 語法：先比對語言名稱（不分大小寫），再當副檔名／別名找（rs、py、js、sh…）。
fn fence_language(lang: &str) -> Option<&'static egui_kit_syntax::Language> {
    // 圍欄的資訊字串可能帶其他東西（```rust,ignore、```js {1,3}）：只取第一個字
    let word = lang
        .split(|c: char| c.is_whitespace() || c == ',' || c == '{')
        .next()
        .unwrap_or("")
        .trim();
    if word.is_empty() {
        return None;
    }
    egui_kit_syntax::all_languages()
        .into_iter()
        .find(|l| l.name.eq_ignore_ascii_case(word))
        .or_else(|| egui_kit_syntax::language_for_name(word))
        .or_else(|| {
            // 圍欄常寫全名或別名（```powershell、```typescript、```csharp），換成對應的副檔名再找
            let ext = match word.to_ascii_lowercase().as_str() {
                "powershell" | "pwsh" | "shell" | "console" | "terminal" | "shellscript" => "sh",
                "typescript" => "ts",
                "javascript" | "node" => "js",
                "python" | "python3" => "py",
                "csharp" | "c#" => "cs",
                "c++" => "cpp",
                "golang" => "go",
                "kotlin" => "kt",
                "yaml" => "yml",
                "xhtml" => "html",
                "markdown" => "md",
                _ => return None,
            };
            egui_kit_syntax::language_for_name(&format!("x.{ext}"))
        })
}

/// 把程式碼依語法上色，排成一份可以直接顯示的文字。
fn highlighted_job(
    language: &egui_kit_syntax::Language,
    text: &str,
    font: &egui::FontId,
    plain: egui::Color32,
    colors: &[egui::Color32; 7],
) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    let mut state = egui_kit_syntax::State::default();
    let body = text.strip_suffix('\n').unwrap_or(text);
    for (n, line) in body.split('\n').enumerate() {
        if n > 0 {
            job.append("\n", 0.0, egui::TextFormat::simple(font.clone(), plain));
        }
        let (spans, end) = egui_kit_syntax::highlight_line(language, line, state);
        state = end;
        let chars: Vec<char> = line.chars().collect();
        let mut kinds = vec![egui_kit_syntax::Kind::Plain; chars.len()];
        for (range, kind) in spans {
            for k in kinds.iter_mut().take(range.end).skip(range.start) {
                *k = kind;
            }
        }
        // 同一種顏色連續的字合成一段
        let mut i = 0;
        while i < chars.len() {
            let kind = kinds[i];
            let mut j = i;
            while j < chars.len() && kinds[j] == kind {
                j += 1;
            }
            let color = match kind {
                egui_kit_syntax::Kind::Plain => plain,
                k => colors[k as usize],
            };
            let piece: String = chars[i..j].iter().collect();
            job.append(&piece, 0.0, egui::TextFormat::simple(font.clone(), color));
            i = j;
        }
    }
    job
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn images_keep_their_size_below_the_first_screen() {
        let size = |width, height, source: [f32; 2], room: f32| {
            sized_image(egui::Image::new("bytes://x.png"), width, height, 400.0)
                .calc_size(egui::vec2(400.0, room), Some(source.into()))
        };
        // 剩下的高度是 0（捲動範圍裡第一個畫面以下）和還很多時，大小要一樣
        for room in [0.0, 1000.0] {
            assert_eq!(size(None, None, [300.0, 150.0], room), egui::vec2(300.0, 150.0), "原本的大小");
            assert_eq!(size(None, None, [800.0, 400.0], room), egui::vec2(400.0, 200.0), "不超過版面寬度");
            assert_eq!(size(None, None, [100.0, 960.0], room), egui::vec2(50.0, 480.0), "太高的縮小");
            assert_eq!(size(Some(200.0), None, [300.0, 150.0], room), egui::vec2(200.0, 100.0));
            assert_eq!(size(None, Some(75.0), [300.0, 150.0], room), egui::vec2(150.0, 75.0));
            assert_eq!(size(Some(24.0), Some(24.0), [48.0, 48.0], room), egui::vec2(24.0, 24.0));
        }
    }

    #[test]
    fn stretched_tables_are_drawn_exactly_as_wide_as_the_pane() {
        for columns in [1, 2, 3, 7] {
            let mut widths = vec![64.0; columns];
            let extra = drawn_extra(columns, 16.0, 12.0);
            stretch(&mut widths, 900.0 - extra);
            assert!((widths.iter().sum::<f32>() + extra - 900.0).abs() < 0.01, "{columns}");
        }
    }

    #[test]
    fn corner_buttons_stay_inside_the_visible_area() {
        let clip = egui::Rect::from_min_max(egui::pos2(0.0, 100.0), egui::pos2(300.0, 500.0));
        // 和窗格一樣寬的圖在最頂端、捲到一半、在中間，以及右邊有空位的小圖在最頂端
        for (left, top, width) in [(0.0, 100.0, 300.0), (0.0, 40.0, 300.0), (0.0, 250.0, 300.0), (0.0, 100.0, 50.0)] {
            let rect = egui::Rect::from_min_size(egui::pos2(left, top), egui::vec2(width, 200.0));
            let origin = button_origin(rect, clip);
            let right = origin.x + 2.0 * BUTTON_SIZE + BUTTON_GAP;
            assert!(origin.y >= clip.top() && right <= clip.right(), "{rect:?} -> {origin:?}");
        }
        // 上面放得下時仍放在圖的外面
        let rect = egui::Rect::from_min_size(egui::pos2(0.0, 250.0), egui::vec2(300.0, 100.0));
        assert!(button_origin(rect, clip).y + BUTTON_SIZE < rect.top());
    }

    #[test]
    fn hits_split_the_text_and_convert_to_char_positions() {
        let text = "see [REPDF] and repdf, 再來一個 repdf。";
        let hits: Vec<_> = text
            .to_lowercase()
            .match_indices("repdf")
            .map(|(i, m)| i..i + m.len())
            .collect();
        let pieces = split_by_ranges(text, &hits);
        assert_eq!(pieces.iter().map(|p| p.0).collect::<String>(), text, "接起來等於原文");
        assert_eq!(
            pieces.iter().filter(|p| p.1).map(|p| p.0).collect::<Vec<_>>(),
            ["REPDF", "repdf", "repdf"]
        );
        // 中文在前面：字元位置不是位元組位置
        let all: Vec<char> = text.chars().collect();
        for r in to_char_ranges(text, &hits) {
            assert_eq!(all[r].iter().collect::<String>().to_lowercase(), "repdf");
        }
    }

    #[test]
    fn code_fence_languages_are_found_and_colored() {
        for name in ["rust", "Rust", "rs", "python", "py", "js", "rust,ignore"] {
            assert!(fence_language(name).is_some(), "{name}");
        }
        assert!(fence_language("").is_none());
        assert!(fence_language("no-such-language").is_none());
        let lang = fence_language("rust").unwrap();
        let colors = [
            egui::Color32::GRAY,
            egui::Color32::GREEN,
            egui::Color32::YELLOW,
            egui::Color32::BLUE,
            egui::Color32::RED,
            egui::Color32::WHITE,
            egui::Color32::BLACK,
        ];
        let font = egui::FontId::monospace(12.0);
        let job = highlighted_job(lang, "fn main() {}\n// 註解\n", &font, egui::Color32::LIGHT_GRAY, &colors);
        assert_eq!(job.text, "fn main() {}\n// 註解", "文字不能增減（尾端換行除外）");
        let has = |c| job.sections.iter().any(|s| s.format.color == c);
        assert!(has(egui::Color32::RED), "fn 是關鍵字");
        assert!(has(egui::Color32::GREEN), "註解有顏色");
    }

    fn png(dir: &Path, name: &str, w: u32, h: u32) -> PathBuf {
        let path = dir.join(name);
        image::RgbaImage::new(w, h).save(&path).unwrap();
        path
    }

    #[test]
    fn image_widths_are_read_from_the_file_header_and_cached() {
        let dir = tempfile::tempdir().unwrap();
        let ctx = egui::Context::default();
        let slider = png(dir.path(), "slider.png", 130, 20);
        assert_eq!(pixel_width(&ctx, &slider), Some(130.0));
        std::fs::remove_file(&slider).unwrap();
        assert_eq!(
            pixel_width(&ctx, &slider),
            Some(130.0),
            "第二次用快取，不再讀檔"
        );
        assert_eq!(pixel_width(&ctx, &dir.path().join("沒有這個檔.png")), None);
        std::fs::write(dir.path().join("a.svg"), "<svg/>").unwrap();
        assert_eq!(
            pixel_width(&ctx, &dir.path().join("a.svg")),
            None,
            "SVG 讀不出像素寬度"
        );
    }

    #[test]
    fn table_column_width_estimates_follow_width_attributes_then_real_sizes_with_a_cap() {
        let dir = tempfile::tempdir().unwrap();
        png(dir.path(), "icon.png", 24, 24);
        png(dir.path(), "wide.png", 900, 40);
        let ctx = egui::Context::default();
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            let img = |url: &str, width: Option<f32>| SpanImage {
                url: url.into(),
                width,
                ..Default::default()
            };
            let base = Some(dir.path());
            assert_eq!(
                estimated_width(ui, &img("icon.png", Some(16.0)), base),
                16.0,
                "寫了 width 就用它"
            );
            assert_eq!(
                estimated_width(ui, &img("icon.png", None), base),
                24.0,
                "沒寫就用真實的寬度"
            );
            assert_eq!(
                estimated_width(ui, &img("wide.png", None), base),
                240.0,
                "太寬的最多算 240"
            );
            assert_eq!(
                estimated_width(ui, &img("nope.png", None), base),
                64.0,
                "讀不到的先當 64"
            );
            assert_eq!(
                estimated_width(ui, &img("https://x.y/a.png", None), base),
                64.0,
                "遠端圖片不讀"
            );
        });
        output.textures_delta.clear();
    }

    #[test]
    fn local_paths_resolve_against_the_document_folder_and_remote_urls_do_not() {
        let base = Path::new("C:/docs");
        assert_eq!(
            local_path("img/a%20b.png", Some(base)),
            Some(base.join("img/a b.png"))
        );
        assert_eq!(local_path("https://example.com/a.png", Some(base)), None);
        assert_eq!(local_path("HTTP://example.com/a.png", Some(base)), None);
        assert_eq!(local_path("data:image/png;base64,AAAA", Some(base)), None);
        assert_eq!(local_path("a.png", None), Some(PathBuf::from("a.png")));
    }
}
