# egui-kit

[繁體中文](README.md)

egui modules shared by FEditor and mfm.

| Crate | Contents | Depends on egui |
|---|---|---|
| `egui-kit-syntax` | Line-based syntax highlighting, built-in languages, user language files (`*.conf`) | No |
| `egui-kit-scheme` | Color scheme format, built-in schemes, custom scheme files, conversion to `Visuals` | Yes (0.38) |
| `egui-kit-tr` | Translation hook for interface strings | No |
| `egui-kit-markdown` | Parsing and drawing of Markdown, math, Mermaid and DOT diagrams | Yes (0.38) |

## Usage

```toml
egui-kit-syntax = { git = "https://github.com/codemee/egui-kit.git", tag = "v0.2.5" }
egui-kit-scheme = { git = "https://github.com/codemee/egui-kit.git", tag = "v0.2.5" }
egui-kit-tr = { git = "https://github.com/codemee/egui-kit.git", tag = "v0.2.5" }
egui-kit-markdown = { git = "https://github.com/codemee/egui-kit.git", tag = "v0.2.5" }
```

To change the crates and an application together, add this to the application's `Cargo.toml` temporarily (don't commit it):

```toml
[patch."https://github.com/codemee/egui-kit.git"]
egui-kit-syntax = { path = "../egui-kit/crates/syntax" }
egui-kit-scheme = { path = "../egui-kit/crates/scheme" }
egui-kit-tr = { path = "../egui-kit/crates/tr" }
egui-kit-markdown = { path = "../egui-kit/crates/markdown" }
```

- **Translation**: call `egui_kit_tr::set_translator(your_lookup)` at startup; without it the Chinese text is shown.
- **Translation tables**: kept in each application; check coverage against each crate's `STRINGS` list.
- **Folders**: the crates don't decide where configuration lives; the application passes in the language and scheme folders.
- **Built-in languages**: defined in [`crates/syntax/languages`](crates/syntax/languages) in the same format as custom language files, so any of them can be copied and edited. The format is described at `parse_language`.
- **Language file precedence**: when `load_user_languages` gets several folders, earlier ones win.

## egui-kit-markdown

```rust
egui_extras::install_image_loaders(ctx);             // images in documents
egui_kit_markdown::set_host(egui_kit_markdown::Host {
    cjk_font: my_cjk_font,                           // Chinese text in diagrams
    load_font: my_load_font,                         // diagram font (required to draw diagrams)
    ..Default::default()
});

let blocks = egui_kit_markdown::parse_markdown(&text);   // may run in the background
egui_kit_markdown::show(ui, &blocks, base_dir, 0, &mut sync);
if let Some(url) = egui_kit_markdown::take_clicked_link(ui.ctx()) {
    // the application decides how to open it
}
```

| `Host` field | Purpose |
|---|---|
| `syntax_colors` | Colors of code blocks |
| `button` | Copy and save buttons on diagrams and formulas |
| `load_font`, `default_font_name`, `cjk_font` | Diagram fonts |
| `can_read` | Whether an image file may be read |
| `open_url` | How web and mail links are opened (restrict protocols here) |

## Tests

```sh
cargo test
```

## License

| Crate | License |
|---|---|
| `egui-kit-syntax`, `egui-kit-scheme`, `egui-kit-tr` | [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your option |
| `egui-kit-markdown` | [GPL-3.0-or-later](crates/markdown/LICENSE) |
