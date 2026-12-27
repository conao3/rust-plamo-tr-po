<p align="center"><img src="docs/assets/banner.png" alt="plamo-tr-po: Translate gettext PO files with PLaMo Translate" width="880"></p>
<p align="center"><strong>Translate gettext PO files with PLaMo Translate</strong></p>
<p align="center"><a href="https://github.com/conao3/rust-plamo-tr-po/actions/workflows/ci.yml"><img src="https://github.com/conao3/rust-plamo-tr-po/actions/workflows/ci.yml/badge.svg?branch=master" alt="CI"></a> <a href="LICENSE"><img src="https://img.shields.io/github/license/conao3/rust-plamo-tr-po" alt="License: Apache-2.0"></a> <a href="https://github.com/conao3/rust-plamo-tr-po/stargazers"><img src="https://img.shields.io/github/stars/conao3/rust-plamo-tr-po?style=flat" alt="GitHub stars"></a></p>
<p align="center"><a href="#quick-start">Quick start</a> | <a href="#commands">Commands</a> | <a href="#license">License</a></p>
<h1>plamo-tr-po</h1>

Maintaining gettext `.po` translation catalogs manually takes time, and generic batch scripts risk overwriting carefully edited strings. `plamo-tr-po` fills untranslated `.po` entries in place using PLaMo Translate (via `plamo-tr`) while leaving every existing hand-written translation untouched. It also checks `.po` files for catalog issues before or after translation.

## Quick start

`plamo-tr-po` requires a valid PLaMo auth file for translation requests. Run it directly with Nix or install from GitHub with Cargo.

### Run with Nix

```bash
nix run github:conao3/rust-plamo-tr-po -- help
```

### Install with Cargo

```bash
cargo install --git https://github.com/conao3/rust-plamo-tr-po
```

### Before and after

Existing translations remain unchanged, while empty `msgstr` entries are translated in place:

```po
# Before
msgid "Save file"
msgstr "ファイルを保存"

msgid "Close window"
msgstr ""
```

```po
# After
msgid "Save file"
msgstr "ファイルを保存"

msgid "Close window"
msgstr "ウィンドウを閉じる"
```

## Commands

### Translate `.po` files in place

```bash
plamo-tr-po po-file translate-po-files \
  --po-files locale/ja/LC_MESSAGES/messages.po \
  --source-language en \
  --target-language ja \
  --format plain
```

### Check `.po` files

```bash
plamo-tr-po po-file check-po-files
```

### Options for `translate-po-files`

| Option | Description |
| --- | --- |
| `--po-files <PATH>...` | One or more gettext `.po` file paths to update in place. |
| `--source-language <lang>` | Source language of `msgid` strings. |
| `--target-language <lang>` | Target language for generated `msgstr` translations (optional when inferred). |
| `--format plain\|html` | Input text mode for preserving plain text or HTML markup. |
| `--skip-context <regex>` | Regular expression matching `msgctxt` values to skip during translation. |

## License

Licensed under the Apache License 2.0. See [LICENSE](LICENSE) for full terms.
