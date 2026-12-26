<p align="center">
  <img src="docs/assets/banner.png" alt="plamo-tr-po: Translate gettext PO files with PLaMo Translate" width="880">
</p>

<p align="center"><strong>Translate gettext PO files with PLaMo Translate</strong></p>

<p align="center">
  <a href="https://github.com/conao3/rust-plamo-tr-po/actions/workflows/ci.yml"><img src="https://github.com/conao3/rust-plamo-tr-po/actions/workflows/ci.yml/badge.svg?branch=master" alt="CI"></a>
  <a href="LICENSE"><img src="https://img.shields.io/github/license/conao3/rust-plamo-tr-po" alt="License: Apache-2.0"></a>
  <a href="https://github.com/conao3/rust-plamo-tr-po/stargazers"><img src="https://img.shields.io/github/stars/conao3/rust-plamo-tr-po?style=flat" alt="GitHub stars"></a>
</p>

<p align="center">
  <a href="#usage">Usage</a> |
  <a href="#command-line">Command line</a> |
  <a href="#install">Install</a> |
  <a href="#development">Development</a>
</p>

# plamo-tr-po

plamo-tr-po fills gettext PO files with machine translations from [PLaMo Translate](https://translate.preferredai.jp/). It calls PLaMo Translate through the [plamo-tr](https://github.com/conao3/rust-plamo-tr) library and writes the translations back into your PO files.

- It translates untranslated entries and the fuzzy entries it translated on an earlier run, and leaves your hand-written translations alone.
- With `--format html`, it keeps code, key bindings, and the other tags of HTML msgids as they are.
- It saves the files while it runs, so you can stop a long run and pick it up later.

plamo-tr-po is an unofficial tool and isn't affiliated with Preferred Networks.

## Usage

```console
$ plamo-tr-po po-file translate-po-files --source-language en --format html --skip-context "<(pre|style|script)>" --po-files po/emacs.ja.po
108 distinct msgids in 108 entries to translate; 13 entries skipped by --skip-context; 0 fuzzy entries with a human translation left as is
{
  "PoFiles": [
    "po/emacs.ja.po"
  ],
  "DryRun": false,
  "PendingMsgidCount": 108,
  "PendingEntryCount": 108,
  "SkippedEntryCount": 13,
  "HumanFuzzyEntryCount": 0,
  "TranslatedMsgidCount": 108,
  "RejectedMsgidCount": 0
}
```

Add `--dry-run` to count the entries to translate without calling PLaMo Translate or touching the files. To validate a catalog and count all entries, including plurals and human translations, use the offline check instead:

```console
$ plamo-tr-po po-file check-po-files --po-files po/emacs.ja.po
$ plamo-tr-po po-file check-po-files --po-files po/emacs.ja.po --fail-on-untranslated
```

The check needs no credentials, network, or language header. It reports translated, untranslated, fuzzy, and plural entry counts, plus obsolete blocks. These counts can overlap: a fuzzy entry may also have an empty translation, and a plural entry is untranslated if any of its forms is empty. Header and obsolete entries do not count toward translation status. With `--fail-on-untranslated`, the check still prints its report and exits 254 when any active translation is empty. It does not replace gettext's `msgfmt --check`, which checks additional catalog-wide rules.

### What it changes in your PO files

plamo-tr-po edits the files in place:

- It translates untranslated entries, and fuzzy entries that it translated before. It gives each translation the translator comment `# Machine-translated by PLaMo Translate.` and removes the `fuzzy` flag and the previous msgid (`#|`).
- A fuzzy entry without that comment is left for a person to review, even if the translation is empty. After you correct a machine translation by hand, remove the comment from the entry.
- It translates each msgid once per target language, even when it appears under different contexts or in several files. Plural entries, obsolete entries, and headers are never sent for translation.
- It keeps untouched entries, separators, line endings, and the original final newline (if any). PO files must be UTF-8, and translation stops with an error if the header declares another charset, including the `CHARSET` template value.
- It takes the target language from the `Language` header of each file unless you give `--target-language`.
- It writes progress to stderr without logging the strings being translated. It saves each file atomically and refuses to overwrite a file if it detects edits made since the previous read or save. It saves every `--save-every` seconds, so an interrupted run keeps translations saved so far. If one file cannot be saved, it still saves the others before it stops with an error. It prints the summary to stdout when the run ends.

If a batch fails or returns the wrong number of results, plamo-tr-po retries the msgids one at a time. It also retries individual translations that fail validation, such as missing placeholders in entries marked `c-format`, `objc-format`, `python-format`, `php-format`, or `python-brace-format`. If the retry fails, it leaves the original entry unchanged.

### Translation parameters

| Parameter | Meaning |
|---|---|
| `--po-files <PATH>...` | PO files to translate in place (space-separated). Required. |
| `--source-language <LANG>` | Source language of the msgids. PLaMo Translate detects it when you omit it. |
| `--target-language <LANG>` | Target language. Defaults to the `Language` header. |
| `--format <plain\|html>` | Markup of the msgids. With `html`, plamo-tr-po sends the contents of `code`, `kbd`, `pre`, `samp`, and `var` elements as placeholders and keeps them as they are, and rejects a translation that changes or crosses the other tags. |
| `--skip-context <REGEX>` | Leave entries untranslated when an extracted comment (`#.`) matches, such as `<pre>` for code blocks that po4a extracts. |
| `--batch-size`, `--batch-chars` | How many msgids and characters go into 1 request (20 and 4000). A msgid longer than `--batch-chars` is sent whole in its own request. |
| `--jobs` | Requests in flight (4). |
| `--limit <N>` | Stop after N distinct msgids per run. A zero limit reports the plan without signing in or writing files. |
| `--save-every <SECONDS>` | Interval between saves (60). |
| `--dry-run` / `--no-dry-run` | Only count the entries to translate. |
| `--auth-file <PATH>` | Login file of PLaMo Translate (`PLAMO_AUTH_FILE`). The plamo-tr README shows how to create it. |

### Command line

Commands follow the AWS CLI grammar: `plamo-tr-po [global options] <command> <subcommand> [--parameter value ...]`.

- plamo-tr-po reads a value starting with `file://` from that file, and `file:///dev/stdin` reads standard input.
- Global options: `--output json|text|table` (default `json`), `--debug`, `--version`.
- `help` works at each level: `plamo-tr-po help`, `plamo-tr-po po-file help`, `plamo-tr-po po-file translate-po-files help`.

| Exit code | Meaning |
|---|---|
| 0 | Success. |
| 252 | Invalid command or parameter, including a missing `--auth-file`. |
| 254 | A PO file cannot be loaded, translation has no usable `Language` header or finds a charset other than UTF-8, sign-in fails, or the check finds empty translations with `--fail-on-untranslated`. |
| 255 | Other failures, such as an unreadable auth file or a failed save. |

## Install

```console
$ nix run github:conao3/rust-plamo-tr-po -- help
$ cargo install --git https://github.com/conao3/rust-plamo-tr-po
```

## Development

```console
$ nix develop
$ make check
```

`make check` runs `nix fmt -- --ci`, `cargo clippy --all-targets -- -D warnings`, and `cargo test`. The tests don't call PLaMo Translate.

## License

Apache-2.0
