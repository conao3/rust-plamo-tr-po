//! A line-preserving reader and writer for UTF-8 gettext PO files.

use std::fmt::Write as _;
use std::ops::Range;
use std::sync::LazyLock;

use anyhow::{Context, Result, bail, ensure};
use regex::Regex;

pub const MACHINE_COMMENT: &str = "# Machine-translated by PLaMo Translate.";

pub struct PoFile {
    entries: Vec<Entry>,
    fragments: Vec<Fragment>,
    bom: bool,
}

enum Fragment {
    Entry(usize),
    Separator(String),
}

pub struct Entry {
    lines: Vec<String>,
    state: State,
    msgid: String,
    msgstr: String,
    plural_has_empty: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Trivia,
    Header,
    Obsolete,
    Plural,
    Untranslated,
    Fuzzy,
    Translated,
}

impl PoFile {
    pub fn parse(text: &str) -> Result<Self> {
        let mut file = Self {
            entries: Vec::new(),
            fragments: Vec::new(),
            bom: text.starts_with('\u{feff}'),
        };
        let mut lines = Vec::new();
        let mut separators = Vec::new();
        let mut start = 1;
        let mut has_translation = false;
        let mut obsolete = false;
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        for (offset, raw) in text.split_inclusive('\n').enumerate() {
            let line_number = offset + 1;
            let line = contents(raw).trim_start();
            let directive = directive(line).map(|(keyword, _)| keyword);
            if line.is_empty() {
                separators.push(raw);
                continue;
            }
            let next_obsolete = line.starts_with("#~");
            let starts_message = matches!(directive, Some(Field::Id | Field::Context));
            let continues_translation =
                line.starts_with('"') || matches!(directive, Some(Field::Translation(Some(_))));
            if (obsolete && (!next_obsolete || !separators.is_empty()))
                || (has_translation && (starts_message || line.starts_with('#')))
                || (has_translation && !separators.is_empty() && !continues_translation)
            {
                file.push_entry(&mut lines, start)?;
                has_translation = false;
                obsolete = false;
            }
            if lines.is_empty() {
                file.push_separators(&mut separators);
                start = line_number;
            } else {
                lines.extend(separators.drain(..).map(str::to_owned));
            }
            obsolete |= next_obsolete;
            has_translation |= matches!(directive, Some(Field::Translation(_)));
            lines.push(raw.to_owned());
        }
        file.push_entry(&mut lines, start)?;
        file.push_separators(&mut separators);
        Ok(file)
    }

    fn push_entry(&mut self, lines: &mut Vec<String>, start: usize) -> Result<()> {
        if !lines.is_empty() {
            let entry = Entry::parse(std::mem::take(lines), start)?;
            self.fragments.push(Fragment::Entry(self.entries.len()));
            self.entries.push(entry);
        }
        Ok(())
    }

    fn push_separators(&mut self, separators: &mut Vec<&str>) {
        if !separators.is_empty() {
            self.fragments
                .push(Fragment::Separator(separators.concat()));
            separators.clear();
        }
    }

    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    pub fn entry_mut(&mut self, index: usize) -> &mut Entry {
        &mut self.entries[index]
    }

    fn header(&self) -> Option<&str> {
        self.entries
            .iter()
            .find(|entry| entry.state() == State::Header)
            .map(|entry| entry.msgstr.as_str())
    }

    /// The charset parameter of the Content-Type header, if any.
    pub fn charset(&self) -> Option<&str> {
        // The first alternative skips quoted values of other parameters.
        static CHARSET: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r#"(?i)"[^"]*"|(?:^|[;\s])charset\s*=\s*(?:"([^"]*)"|([^;\s]*))"#)
                .expect("valid charset regex")
        });
        let content_type = self.header()?.lines().find_map(|line| {
            let (name, value) = line.split_once(':')?;
            name.trim()
                .eq_ignore_ascii_case("Content-Type")
                .then_some(value)
        })?;
        CHARSET
            .captures_iter(content_type)
            .find_map(|found| found.get(1).or(found.get(2)))
            .map(|charset| charset.as_str())
    }

    pub fn language(&self) -> Option<&str> {
        self.header()?.lines().find_map(|line| {
            line.strip_prefix("Language:")
                .map(str::trim)
                .filter(|language| !language.is_empty())
        })
    }

    pub fn to_text(&self) -> String {
        let mut text = String::new();
        if self.bom {
            text.push('\u{feff}');
        }
        for fragment in &self.fragments {
            match fragment {
                Fragment::Entry(index) => {
                    for line in &self.entries[*index].lines {
                        text.push_str(line);
                    }
                }
                Fragment::Separator(separator) => text.push_str(separator),
            }
        }
        text
    }
}

fn ending(line: &str) -> &str {
    if line.ends_with("\r\n") {
        "\r\n"
    } else if line.ends_with('\n') {
        "\n"
    } else {
        ""
    }
}

fn contents(line: &str) -> &str {
    &line[..line.len() - ending(line).len()]
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Field {
    Context,
    Id,
    Plural,
    Translation(Option<usize>),
}

fn directive(line: &str) -> Option<(Field, &str)> {
    let line = line.trim_start();
    let split = line.find([' ', '\t', '"', '[']).unwrap_or(line.len());
    let rest = line[split..].trim_start();
    let field = match &line[..split] {
        "msgctxt" => Field::Context,
        "msgid" => Field::Id,
        "msgid_plural" => Field::Plural,
        "msgstr" => {
            if let Some(indexed) = rest.strip_prefix('[') {
                let (number, quoted) = indexed.split_once(']')?;
                let number = number.trim();
                if number.is_empty() || !number.bytes().all(|byte| byte.is_ascii_digit()) {
                    return None;
                }
                return Some((
                    Field::Translation(Some(number.parse().ok()?)),
                    quoted.trim_start(),
                ));
            }
            Field::Translation(None)
        }
        _ => return None,
    };
    Some((field, rest))
}

impl Entry {
    fn parse(lines: Vec<String>, start: usize) -> Result<Self> {
        let mut entry = Self {
            lines,
            state: State::Trivia,
            msgid: String::new(),
            msgstr: String::new(),
            plural_has_empty: false,
        };
        if entry.lines.iter().all(|line| {
            let line = contents(line).trim_start();
            line.is_empty() || line.starts_with('#')
        }) {
            if entry
                .lines
                .iter()
                .any(|line| contents(line).trim_start().starts_with("#~"))
            {
                entry.state = State::Obsolete;
            }
            return Ok(entry);
        }

        let mut at = 0;
        let mut fields = Vec::new();
        while at < entry.lines.len() {
            let line = contents(&entry.lines[at]).trim_start();
            if line.is_empty()
                || (line.starts_with('#') && !line.starts_with("#~") && fields.is_empty())
            {
                at += 1;
                continue;
            }
            let line_number = start + at;
            let (keyword, quoted) = directive(line)
                .with_context(|| format!("expected a PO field at line {line_number}"))?;
            let mut decoded = Vec::new();
            // gettext also accepts a string that starts on the line after its keyword.
            let mut has_string = !quoted.is_empty();
            if has_string {
                decode_quoted(quoted, &mut decoded)
                    .with_context(|| format!("invalid PO string at line {line_number}"))?;
            }
            at += 1;
            while at < entry.lines.len() {
                let continuation = contents(&entry.lines[at]).trim_start();
                if continuation.is_empty() {
                    at += 1;
                    continue;
                }
                if !continuation.starts_with('"') {
                    break;
                }
                decode_quoted(continuation, &mut decoded)
                    .with_context(|| format!("invalid PO string at line {}", start + at))?;
                has_string = true;
                at += 1;
            }
            ensure!(has_string, "missing PO string at line {line_number}");
            let decoded = String::from_utf8(decoded)
                .ok()
                .with_context(|| format!("PO string is not UTF-8 at line {line_number}"))?;
            fields.push((keyword, decoded));
        }

        let mut fields = fields.into_iter().peekable();
        let contextual = fields.next_if(|field| field.0 == Field::Context).is_some();
        entry.msgid = fields
            .next_if(|field| field.0 == Field::Id)
            .map(|(_, value)| value)
            .with_context(|| format!("expected msgid in PO entry starting at line {start}"))?;
        if let Some((_, plural)) = fields.next_if(|field| field.0 == Field::Plural) {
            ensure!(
                !entry.msgid.is_empty() && !plural.is_empty(),
                "empty plural msgid in PO entry starting at line {start}"
            );
            let mut count = 0;
            for (field, translation) in fields {
                ensure!(
                    field == Field::Translation(Some(count)),
                    "expected msgstr[{count}] in PO entry starting at line {start}"
                );
                count += 1;
                entry.plural_has_empty |= translation.is_empty();
            }
            ensure!(
                count != 0,
                "missing plural msgstr in PO entry starting at line {start}"
            );
            entry.state = State::Plural;
        } else {
            entry.msgstr = fields
                .next_if(|field| field.0 == Field::Translation(None))
                .map(|(_, value)| value)
                .with_context(|| format!("expected msgstr in PO entry starting at line {start}"))?;
            ensure!(
                fields.next().is_none(),
                "unexpected field in PO entry starting at line {start}"
            );
            entry.state = if !contextual && entry.msgid.is_empty() {
                State::Header
            } else if entry.has_flag("fuzzy") && !entry.is_machine_translated() {
                // Even an empty human-fuzzy entry may have been marked intentionally.
                State::Fuzzy
            } else if entry.msgstr.is_empty() {
                State::Untranslated
            } else if entry.has_flag("fuzzy") {
                State::Fuzzy
            } else {
                State::Translated
            };
        }
        Ok(entry)
    }

    fn translation_range(&self) -> Range<usize> {
        let start = self
            .lines
            .iter()
            .position(|line| {
                directive(contents(line))
                    .is_some_and(|(field, _)| field == Field::Translation(None))
            })
            .expect("a translatable entry has a valid msgstr");
        let mut end = start + 1;
        for (offset, line) in self.lines[start + 1..].iter().enumerate() {
            let line = contents(line).trim_start();
            if line.starts_with('"') {
                end = start + offset + 2;
            } else if !line.is_empty() {
                break;
            }
        }
        start..end
    }

    pub fn msgid(&self) -> &str {
        &self.msgid
    }

    fn flags(&self) -> impl Iterator<Item = &str> {
        self.lines
            .iter()
            .filter_map(|line| {
                let line = contents(line).trim_start();
                line.strip_prefix("#,").or_else(|| line.strip_prefix("#="))
            })
            .flat_map(split_flags)
    }

    pub fn has_empty_translation(&self) -> bool {
        if self.state == State::Plural {
            self.plural_has_empty
        } else {
            self.msgstr.is_empty()
        }
    }

    pub fn has_flag(&self, flag: &str) -> bool {
        self.flags().any(|value| value == flag)
    }

    /// The extracted comments (marker excluded).
    pub fn extracted_comments(&self) -> impl Iterator<Item = &str> {
        self.lines
            .iter()
            .filter_map(|line| contents(line).trim_start().strip_prefix("#."))
            .map(str::trim)
    }

    pub fn is_machine_translated(&self) -> bool {
        self.lines
            .iter()
            .any(|line| contents(line).trim_start() == MACHINE_COMMENT)
    }

    pub fn state(&self) -> State {
        self.state
    }

    /// Replace msgstr, clear only the fuzzy flag and previous-string comments,
    /// and mark the entry without touching any other lines.
    pub fn set_machine_translation(&mut self, translation: &str) {
        let range = self.translation_range();
        let fallback = self
            .lines
            .iter()
            .map(|line| ending(line))
            .find(|ending| !ending.is_empty())
            .unwrap_or("\n");
        let last = ending(&self.lines[range.end - 1]);
        let eol = ending(&self.lines[range.start]);
        let eol = if eol.is_empty() { fallback } else { eol };
        let marker = format!("{MACHINE_COMMENT}{fallback}");
        let first = contents(&self.lines[range.start]);
        let indent = &first[..first.len() - first.trim_start().len()];
        let mut encoded = encode(translation, indent, eol, last);
        // Keep blank separators between original string fragments even if the
        // translation uses fewer fragments.
        for line in self.lines[range.clone()].iter().rev() {
            if contents(line).trim().is_empty() {
                encoded.insert(0, line.clone());
            }
        }
        self.lines.splice(range, encoded);
        self.lines.retain_mut(|line| {
            let trimmed = contents(line).trim_start();
            if trimmed.starts_with("#|") {
                return false;
            }
            if let Some(flags) = trimmed
                .strip_prefix("#,")
                .or_else(|| trimmed.strip_prefix("#="))
                && split_flags(flags).any(|flag| flag == "fuzzy")
            {
                let kept = without_fuzzy(flags);
                if kept.is_empty() {
                    return false;
                }
                let start = contents(line).len() - trimmed.len();
                *line = format!("{} {kept}{}", &line[..start + 2], ending(line));
            }
            true
        });
        if !self.is_machine_translated() {
            self.lines.insert(0, marker);
        }
        self.msgstr = translation.to_owned();
        self.state = State::Translated;
    }
}

fn is_flag_separator(c: char) -> bool {
    c == ',' || c.is_ascii_whitespace()
}

/// Flags are separated by commas or whitespace, as in gettext.
fn split_flags(flags: &str) -> impl Iterator<Item = &str> {
    flags
        .split(is_flag_separator)
        .filter(|flag| !flag.is_empty())
}

/// Drop the fuzzy flags with the separators that follow them, keeping the other flags as written.
fn without_fuzzy(flags: &str) -> String {
    let mut kept = String::new();
    let mut rest = flags.trim_start_matches(is_flag_separator);
    while !rest.is_empty() {
        let end = rest.find(is_flag_separator).unwrap_or(rest.len());
        let after = rest[end..].trim_start_matches(is_flag_separator);
        if &rest[..end] != "fuzzy" {
            kept.push_str(&rest[..rest.len() - after.len()]);
        }
        rest = after;
    }
    kept.trim_end_matches(is_flag_separator).to_owned()
}

/// Decode the adjacent quoted strings of one line.
fn decode_quoted(quoted: &str, output: &mut Vec<u8>) -> Result<()> {
    let mut rest = quoted.trim();
    ensure!(!rest.is_empty(), "expected opening quote");
    while !rest.is_empty() {
        rest = decode_string(rest, output)?.trim_start();
    }
    Ok(())
}

/// Decode one quoted string and return the text after its closing quote.
fn decode_string<'a>(quoted: &'a str, output: &mut Vec<u8>) -> Result<&'a str> {
    let mut bytes = quoted.bytes().peekable();
    ensure!(bytes.next() == Some(b'"'), "expected opening quote");
    while let Some(byte) = bytes.next() {
        match byte {
            b'"' => {
                return Ok(&quoted[quoted.len() - bytes.len()..]);
            }
            b'\\' => {
                let escaped = match bytes.next().context("incomplete PO escape")? {
                    b'a' => 0x07,
                    b'b' => 0x08,
                    b't' => b'\t',
                    b'n' => b'\n',
                    b'v' => 0x0b,
                    b'f' => 0x0c,
                    b'r' => b'\r',
                    b'"' => b'"',
                    b'\\' => b'\\',
                    octal @ b'0'..=b'7' => {
                        let mut value = u16::from(octal - b'0');
                        for _ in 0..2 {
                            let Some(digit) = bytes.next_if(|digit| (b'0'..=b'7').contains(digit))
                            else {
                                break;
                            };
                            value = 8 * value + u16::from(digit - b'0');
                        }
                        u8::try_from(value).context("octal PO escape exceeds a byte")?
                    }
                    b'x' => {
                        let mut value = 0u8;
                        ensure!(
                            bytes.peek().is_some_and(u8::is_ascii_hexdigit),
                            "empty hex PO escape"
                        );
                        while let Some(digit) = bytes.next_if(u8::is_ascii_hexdigit) {
                            let digit =
                                (digit as char).to_digit(16).expect("ASCII hex digit") as u8;
                            value = value
                                .checked_mul(16)
                                .and_then(|value| value.checked_add(digit))
                                .context("hex PO escape exceeds a byte")?;
                        }
                        value
                    }
                    _ => bail!("unknown PO escape"),
                };
                ensure!(escaped != 0, "NUL is not supported in PO strings");
                output.push(escaped);
            }
            0 => bail!("NUL is not supported in PO strings"),
            _ => output.push(byte),
        }
    }
    bail!("missing closing quote")
}

fn escape(text: &str) -> String {
    let mut result = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\\' => result.push_str("\\\\"),
            '"' => result.push_str("\\\""),
            '\n' => result.push_str("\\n"),
            '\t' => result.push_str("\\t"),
            '\r' => result.push_str("\\r"),
            other if other.is_ascii_control() => {
                write!(result, "\\{:03o}", u32::from(other)).expect("writing to String");
            }
            other => result.push(other),
        }
    }
    result
}

fn encode(text: &str, indent: &str, ending: &str, last: &str) -> Vec<String> {
    let mut pieces = text.split_inclusive('\n').peekable();
    let first = pieces.next().unwrap_or_default();
    if pieces.peek().is_none() {
        return vec![format!("{indent}msgstr \"{}\"{last}", escape(first))];
    }
    let mut lines = vec![format!("{indent}msgstr \"\"{ending}")];
    for piece in std::iter::once(first).chain(pieces) {
        lines.push(format!("{indent}\"{}\"{ending}", escape(piece)));
    }
    if let Some(line) = lines.last_mut() {
        line.truncate(line.len() - ending.len());
        line.push_str(last);
    }
    lines
}
#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"# SOME DESCRIPTIVE TITLE
msgid ""
msgstr ""
"Content-Type: text/plain; charset=UTF-8\n"
"Language: ja\n"

#. type: Content of: <html><body><h3>
#: Fonts.html:52
msgid "Fonts"
msgstr ""

#: Fonts.html:60
#, fuzzy, no-wrap
#| msgid "The <code>default</code> face."
msgid ""
"The <code>default</code> face is used "
"for \"ordinary\" text."
msgstr "古い訳"

#~ msgid "Gone"
#~ msgstr "消えた"
"#;

    #[test]
    fn reads_states_and_strings() {
        let po = PoFile::parse(SAMPLE).unwrap();
        let states: Vec<State> = po.entries().iter().map(Entry::state).collect();
        assert_eq!(
            states,
            [
                State::Header,
                State::Untranslated,
                State::Fuzzy,
                State::Obsolete
            ]
        );
        assert_eq!(po.language(), Some("ja"));
        assert_eq!(
            po.entries()[2].msgid(),
            "The <code>default</code> face is used for \"ordinary\" text."
        );
    }

    #[test]
    fn keeps_untouched_entries_byte_for_byte() {
        let po = PoFile::parse(SAMPLE).unwrap();
        assert_eq!(po.to_text(), SAMPLE);
    }

    #[test]
    fn stores_machine_translation() {
        let mut po = PoFile::parse(SAMPLE).unwrap();
        po.entry_mut(2)
            .set_machine_translation("<code>default</code> フェイスは\n\"通常の\"テキストに使う。");
        let entry = &po.entries()[2];
        assert_eq!(entry.state(), State::Translated);
        assert!(entry.is_machine_translated());
        assert_eq!(
            entry
                .lines
                .iter()
                .map(|line| contents(line))
                .collect::<Vec<_>>(),
            [
                MACHINE_COMMENT,
                "#: Fonts.html:60",
                "#, no-wrap",
                "msgid \"\"",
                "\"The <code>default</code> face is used \"",
                "\"for \\\"ordinary\\\" text.\"",
                "msgstr \"\"",
                "\"<code>default</code> フェイスは\\n\"",
                "\"\\\"通常の\\\"テキストに使う。\"",
            ]
        );
        let reparsed = PoFile::parse(&po.to_text()).unwrap();
        assert_eq!(
            reparsed.entries()[2].msgstr,
            "<code>default</code> フェイスは\n\"通常の\"テキストに使う。"
        );
    }

    #[test]
    fn drops_flag_line_when_only_fuzzy() {
        let mut po =
            PoFile::parse("#, fuzzy\n#| msgid \"Old\"\nmsgid \"New\"\nmsgstr \"古い\"\n").unwrap();
        po.entry_mut(0).set_machine_translation("新しい");
        assert_eq!(
            po.to_text(),
            format!("{MACHINE_COMMENT}\nmsgid \"New\"\nmsgstr \"新しい\"\n")
        );
    }

    #[test]
    fn decodes_trailing_escaped_quote() {
        let po = PoFile::parse(
            "msgid \"Say \\\"hi\\\"\"\nmsgstr \"\"\n\nmsgid \"\"\n\"First line \"\n\"end \\\"quote\\\"\"\nmsgstr \"\"\n",
        )
        .unwrap();
        assert_eq!(po.entries()[0].msgid(), "Say \"hi\"");
        assert_eq!(po.entries()[1].msgid(), "First line end \"quote\"");
    }

    #[test]
    fn keeps_bom_mixed_newlines_and_trivia_on_partial_rewrite() {
        let po_text = concat!(
            "\u{feff}\r\n \n",
            "#= c-format, fuzzy\r\n",
            "\n",
            "#| msgid \"Old\"\r\n",
            "msgctxt\t\"menu\"\r\n",
            "msgid\"Open %s\"\n",
            "msgstr\t\"\"\r\n",
            "\n",
            "msgctxt \"toolbar\"\n",
            "msgid \"Open %s\"\n",
            "msgstr \"existing\"\n",
            "\t\r\n\r\n",
            "#~ msgid \"obsolete\"\n",
            "#~ msgstr \"old\""
        );
        let mut po = PoFile::parse(po_text).unwrap();
        assert_eq!(po.to_text(), po_text);
        assert_eq!(po.entries()[0].state(), State::Fuzzy);
        assert_eq!(po.entries()[1].state(), State::Translated);
        assert_eq!(po.entries()[2].state(), State::Obsolete);
        po.entry_mut(0).set_machine_translation("開く %s");
        assert_eq!(
            po.to_text(),
            po_text
                .replace(
                    "#= c-format, fuzzy",
                    &format!("{MACHINE_COMMENT}\r\n#= c-format")
                )
                .replace("#| msgid \"Old\"\r\n", "")
                .replace("msgstr\t\"\"", "msgstr \"開く %s\""),
        );
    }

    #[test]
    fn preserves_multiline_escapes_and_no_final_newline() {
        let source = "msgid \"\\141\\x62\"\r\n\r\n\"\\303\"\r\n\"\\251\"\r\nmsgstr \"\"";
        let mut po = PoFile::parse(source).unwrap();
        assert_eq!(po.entries()[0].msgid(), "abé");
        assert_eq!(po.to_text(), source);
        po.entry_mut(0)
            .set_machine_translation("日本語\n\"quoted\" \t\\\u{7}");
        let output = po.to_text();
        assert!(!output.ends_with('\n'));
        assert!(output.contains("\\007"));
        assert_eq!(
            PoFile::parse(&output).unwrap().entries()[0].msgstr,
            "日本語\n\"quoted\" \t\\\u{7}"
        );
    }

    #[test]
    fn separates_flags_by_whitespace_like_gettext() {
        for (flags, kept) in [
            ("#, fuzzy c-format", "#, c-format"),
            ("#, no-wrap fuzzy\tc-format", "#, no-wrap c-format"),
            (
                "#,fuzzy,c-format, range: 0..10",
                "#, c-format, range: 0..10",
            ),
        ] {
            let source = format!("{flags}\nmsgid \"A %s\"\nmsgstr \"B %s\"\n");
            let mut po = PoFile::parse(&source).unwrap();
            assert_eq!(po.entries()[0].state(), State::Fuzzy, "{flags}");
            assert!(po.entries()[0].has_flag("c-format"), "{flags}");
            po.entry_mut(0).set_machine_translation("C %s");
            assert_eq!(
                po.to_text(),
                format!("{MACHINE_COMMENT}\n{kept}\nmsgid \"A %s\"\nmsgstr \"C %s\"\n")
            );
        }
    }

    #[test]
    fn joins_adjacent_strings_and_strings_after_the_keyword_line() {
        let source =
            "msgid \"A\" \"B\\\"\"\"C\"\nmsgstr\n\"\" \"\"\n\nmsgid \"next\"\nmsgstr \"\"\n";
        let mut po = PoFile::parse(source).unwrap();
        assert_eq!(po.to_text(), source);
        assert_eq!(po.entries()[0].msgid(), "AB\"C");
        assert_eq!(po.entries()[0].state(), State::Untranslated);
        po.entry_mut(0).set_machine_translation("訳");
        assert_eq!(
            po.to_text(),
            format!(
                "{MACHINE_COMMENT}\n{}",
                source.replace("msgstr\n\"\" \"\"\n", "msgstr \"訳\"\n")
            )
        );
        for malformed in [
            "msgid\nmsgstr \"\"",
            "msgid \"x\"\nmsgstr",
            "msgid \"x\" \"y\nmsgstr \"\"",
        ] {
            assert!(PoFile::parse(malformed).is_err(), "{malformed}");
        }
    }

    #[test]
    fn accepts_gettext_whitespace_and_leading_zeros_in_plural_indices() {
        let source =
            "msgid \"item\"\nmsgid_plural \"items\"\nmsgstr [ 00 ] \"one\"\nmsgstr[1]\"many\"";
        let po = PoFile::parse(source).unwrap();
        assert_eq!(po.entries()[0].state(), State::Plural);
        assert_eq!(po.to_text(), source);
    }

    #[test]
    fn rejects_bad_escapes_trailing_junk_and_malformed_plurals() {
        for malformed in [
            "msgid \"\\q\"\nmsgstr \"\"",
            "msgid \"x\\\"\nmsgstr \"\"",
            "msgid \"x\" EXTRA\nmsgstr \"\"",
            "msgid \"\\x0\"\nmsgstr \"\"",
            "msgid \"x\"\nmsgstr[0] \"\"",
            "msgid \"x\"\nmsgid_plural \"xs\"\nmsgstr \"\"",
            "msgid \"x\"\nmsgid_plural \"xs\"\nmsgstr[0] \"\"\nmsgstr[2] \"\"",
        ] {
            let error = PoFile::parse(malformed).err().unwrap();
            assert!(error.to_string().contains("line"), "{error}");
        }
    }

    #[test]
    fn preserves_empty_catalogs_and_whitespace_only_catalogs() {
        for source in [
            "",
            "\u{feff}",
            "\r\n\r\n",
            " \t\r\n\t ",
            "# trailing comment",
        ] {
            assert_eq!(PoFile::parse(source).unwrap().to_text(), source);
        }
    }

    #[test]
    fn keeps_crlf_byte_for_byte() {
        let crlf = SAMPLE.replace('\n', "\r\n");
        let po = PoFile::parse(&crlf).unwrap();
        assert_eq!(po.to_text(), crlf);
    }

    #[test]
    fn reads_the_charset_parameter_of_content_type_only() {
        for (header, charset) in [
            ("Content-Type: text/plain; charset=UTF-8", Some("UTF-8")),
            (
                "content-type: text/plain; Charset= utf-8; x=y",
                Some("utf-8"),
            ),
            (
                r#"Content-Type: text/plain; charset=\"UTF-8\""#,
                Some("UTF-8"),
            ),
            ("Content-Type: text/plain charset=EUC-JP", Some("EUC-JP")),
            ("Content-Type: text/plain; charset=", Some("")),
            (r#"Content-Type: text/plain; name=\"; charset=x\""#, None),
            ("Content-Type: text/plain", None),
            ("X-Note: charset=EUC-JP", None),
        ] {
            let text = format!("msgid \"\"\nmsgstr \"{header}\\n\"\n");
            assert_eq!(PoFile::parse(&text).unwrap().charset(), charset, "{header}");
        }
    }
}
