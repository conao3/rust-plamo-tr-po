//! Keep code in HTML msgids out of the translation.
//!
//! Elements such as `<code>` and `<kbd>` are replaced with `<x-N/>`
//! placeholders before the text is sent, and put back afterwards.

const PROTECTED: &[&str] = &["code", "kbd", "pre", "samp", "var"];

pub struct Protected {
    pub text: String,
    pieces: Vec<String>,
    prefix: String,
}

fn tag_name_at(text: &str, at: usize) -> Option<(&str, bool)> {
    let rest = &text[at + 1..];
    let (closing, rest) = match rest.strip_prefix('/') {
        Some(rest) => (true, rest),
        None => (false, rest),
    };
    let end = rest
        .find(|c: char| !c.is_ascii_alphanumeric() && !matches!(c, '-' | ':' | '_'))
        .unwrap_or(rest.len());
    (end > 0).then(|| (&rest[..end], closing))
}

fn tag_end(text: &str, start: usize) -> Option<usize> {
    let mut quote = None;
    for (offset, byte) in text.as_bytes()[start + 1..].iter().copied().enumerate() {
        if let Some(delimiter) = quote {
            if byte == delimiter {
                quote = None;
            }
        } else {
            match byte {
                b'"' | b'\'' => quote = Some(byte),
                b'>' => return Some(start + offset + 2),
                b'<' => return None,
                _ => {}
            }
        }
    }
    None
}

/// Byte offset just past the element that opens at `start`, counting nested
/// elements of the same name.
fn element_end(text: &str, start: usize, name: &str) -> Option<usize> {
    let mut depth = 0;
    let mut at = start;
    while let Some(offset) = text[at..].find('<') {
        let position = at + offset;
        let Some((tag, closing)) = tag_name_at(text, position) else {
            at = position + 1;
            continue;
        };
        let Some(close) = tag_end(text, position) else {
            at = position + 1;
            continue;
        };
        if tag.eq_ignore_ascii_case(name) {
            if closing {
                depth -= 1;
                if depth == 0 {
                    return Some(close);
                }
            } else if !text[position..close].ends_with("/>") {
                depth += 1;
            } else if position == start {
                return None;
            }
        }
        at = close;
    }
    None
}

pub fn protect(text: &str) -> Protected {
    let mut masked = String::with_capacity(text.len());
    let mut pieces = Vec::new();
    let mut prefix = "<x-".to_owned();
    for nonce in 0.. {
        if !text.contains(&prefix) {
            break;
        }
        prefix = format!("<x-plamo-{nonce}-");
    }
    // Without a closing tag no element ends, and looking for the end of each
    // one would take quadratic time.
    let has_closing_tag = text.contains("</");
    let mut at = 0;
    while let Some(offset) = text[at..].find('<') {
        let position = at + offset;
        masked.push_str(&text[at..position]);
        let protected_end = match tag_name_at(text, position) {
            Some((tag, false))
                if has_closing_tag
                    && PROTECTED.iter().any(|name| name.eq_ignore_ascii_case(tag)) =>
            {
                element_end(text, position, tag)
            }
            _ => None,
        };
        match protected_end {
            Some(end) => {
                masked.push_str(&format!("{prefix}{}/>", pieces.len()));
                pieces.push(text[position..end].to_string());
                at = end;
            }
            None => {
                masked.push('<');
                at = position + 1;
            }
        }
    }
    masked.push_str(&text[at..]);
    Protected {
        text: masked,
        pieces,
        prefix,
    }
}

impl Protected {
    /// Put the protected elements back into `translation`, or `None` when a
    /// placeholder is missing or repeated.
    pub fn restore(&self, translation: &str) -> Option<String> {
        if translation.matches(&self.prefix).count() != self.pieces.len() {
            return None;
        }
        let mut result = String::with_capacity(translation.len());
        let mut seen = vec![false; self.pieces.len()];
        let mut remaining = translation;
        while let Some((before, placeholder)) = remaining.split_once(&self.prefix) {
            let (index, after) = placeholder.split_once("/>")?;
            let number = index.parse::<usize>().ok()?;
            if index != number.to_string() || *seen.get(number)? {
                return None;
            }
            seen[number] = true;
            result.push_str(before);
            result.push_str(self.pieces.get(number)?);
            remaining = after;
        }
        result.push_str(remaining);
        Some(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn masks_and_restores_code() {
        let source = r#"Type <kbd class="kbd">C-u <kbd class="key">RET</kbd></kbd> or set <code class="code">font</code>."#;
        let protected = protect(source);
        assert_eq!(protected.text, "Type <x-0/> or set <x-1/>.");
        assert_eq!(
            protected
                .restore("<x-1/> を設定するか <x-0/> と打つ。")
                .as_deref(),
            Some(
                r#"<code class="code">font</code> を設定するか <kbd class="kbd">C-u <kbd class="key">RET</kbd></kbd> と打つ。"#
            )
        );
    }

    #[test]
    fn rejects_lost_or_doubled_placeholders() {
        let protected = protect("<code>a</code> and <code>b</code>");
        assert_eq!(protected.restore("<x-0/> だけ"), None);
        assert_eq!(protected.restore("<x-0/> <x-0/> <x-1/>"), None);
    }

    #[test]
    fn preserves_literal_placeholder_names_and_quoted_tag_delimiters() {
        let source = r#"<x-0/> <code title="1 > 0"><x-1/></code> <code/>"#;
        let protected = protect(source);
        assert_eq!(protected.text, "<x-0/> <x-plamo-0-0/> <code/>");
        assert_eq!(protected.restore(&protected.text).as_deref(), Some(source));
        assert!(protected.restore("<x-plamo-0-99/>").is_none());
    }

    #[test]
    fn leaves_other_tags_and_unclosed_elements() {
        let protected = protect(r#"See <a href="x.html">Files</a> and <code>open"#);
        assert_eq!(
            protected.text,
            r#"See <a href="x.html">Files</a> and <code>open"#
        );
        let unclosed = "<code>".repeat(3);
        assert_eq!(protect(&unclosed).text, unclosed);
    }
}
