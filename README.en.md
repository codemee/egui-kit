# egui-kit

[繁體中文](README.md)

egui modules shared by FEditor and mfm.

| Crate | Contents | Depends on egui |
|---|---|---|
| `egui-kit-syntax` | Line-based syntax highlighting, built-in languages, user language files (`*.conf`) | No |
| `egui-kit-scheme` | Color scheme format, built-in schemes, custom scheme files, conversion to `Visuals` | Yes (0.38) |
| `egui-kit-tr` | Translation hook for interface strings | No |

## Usage

```toml
egui-kit-syntax = { git = "https://github.com/codemee/egui-kit.git", tag = "v0.1.0" }
egui-kit-scheme = { git = "https://github.com/codemee/egui-kit.git", tag = "v0.1.0" }
egui-kit-tr = { git = "https://github.com/codemee/egui-kit.git", tag = "v0.1.0" }
```

To change the crates and an application together, add this to the application's `Cargo.toml` temporarily (don't commit it):

```toml
[patch."https://github.com/codemee/egui-kit.git"]
egui-kit-syntax = { path = "../egui-kit/crates/syntax" }
egui-kit-scheme = { path = "../egui-kit/crates/scheme" }
egui-kit-tr = { path = "../egui-kit/crates/tr" }
```

- **Translation**: call `egui_kit_tr::set_translator(your_lookup)` at startup; without it the Chinese text is shown.
- **Translation tables**: kept in each application; check coverage against each crate's `STRINGS` list.
- **Folders**: the crates don't decide where configuration lives; the application passes in the language and scheme folders.
- **Language file precedence**: when `load_user_languages` gets several folders, earlier ones win.

## Tests

```sh
cargo test
```

## License

[LICENSE-MIT](LICENSE-MIT) or [LICENSE-APACHE](LICENSE-APACHE), at your option.
