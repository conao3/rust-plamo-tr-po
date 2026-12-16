//! Conservative checks for common gettext format flags.

use std::sync::LazyLock;

use regex::Regex;

use crate::po::Entry;

#[derive(Clone, Copy, Default)]
pub struct FormatChecks {
    printf: bool,
    braces: bool,
}

impl FormatChecks {
    pub fn include(&mut self, entry: &Entry) {
        self.printf |= ["c-format", "objc-format", "python-format", "php-format"]
            .iter()
            .any(|flag| entry.has_flag(flag));
        self.braces |= entry.has_flag("python-brace-format");
    }

    pub fn accepts(self, source: &str, translated: &str) -> bool {
        (!self.printf || printf_signature(source) == printf_signature(translated))
            && (!self.braces
                || brace_signature(source)
                    .is_some_and(|signature| Some(signature) == brace_signature(translated)))
    }
}

/// Unnumbered conversions bind arguments in order. Explicitly indexed or
/// named conversions may move, but only if their exact tokens are preserved.
fn printf_signature(text: &str) -> (Vec<&str>, Vec<&str>) {
    static SPEC: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"%%|%(?:[1-9][0-9]*\$|\([^)]+\))?[-+ #0'I]*(?:\*(?:[1-9][0-9]*\$)?|[0-9]+)?(?:\.(?:\*(?:[1-9][0-9]*\$)?|[0-9]*))?(?:hh|ll|[hljztLq])?[diouxXfFeEgGaAcCsSpnrmbDOU@]",
        ).expect("valid printf regex")
    });
    let (ordered, mut indexed): (Vec<_>, Vec<_>) = SPEC
        .find_iter(text)
        .map(|token| token.as_str())
        .partition(|token| {
            let rest = token[1..].trim_start_matches(|c: char| c.is_ascii_digit());
            !rest.starts_with(['$', '(']) && *token != "%%"
        });
    indexed.sort_unstable();
    (ordered, indexed)
}

/// Handle Python replacement fields and escaped braces, including nested
/// format specifiers. Keep auto-numbered arguments in order.
fn brace_signature(text: &str) -> Option<(Vec<&str>, Vec<&str>)> {
    let mut ordered = Vec::new();
    let mut indexed = Vec::new();
    let mut at = 0;
    let bytes = text.as_bytes();
    while at < bytes.len() {
        let start = at;
        at += 1;
        match bytes[start] {
            b'{' if bytes.get(at) == Some(&b'{') => {
                at += 1;
                indexed.push(&text[start..at]);
            }
            b'}' if bytes.get(at) == Some(&b'}') => {
                at += 1;
                indexed.push(&text[start..at]);
            }
            b'}' => return None,
            b'{' => {
                let mut depth = 1usize;
                while let Some(byte) = bytes.get(at) {
                    at += 1;
                    match byte {
                        b'{' => depth += 1,
                        b'}' => {
                            depth -= 1;
                            if depth == 0 {
                                break;
                            }
                        }
                        _ => {}
                    }
                }
                if depth != 0 {
                    return None;
                }
                let token = &text[start..at];
                if matches!(bytes[start + 1], b'}' | b':' | b'!') || token[1..].contains("{}") {
                    ordered.push(token);
                } else {
                    indexed.push(token);
                }
            }
            _ => {}
        }
    }
    indexed.sort_unstable();
    Some((ordered, indexed))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn protects_printf_order_and_indexed_tokens() {
        let checks = FormatChecks {
            printf: true,
            braces: false,
        };
        assert!(!checks.accepts("Hello %s", "こんにちは"));
        assert!(!checks.accepts("%s scored %d", "%d の得点は %s"));
        assert!(checks.accepts("%1$s scored %2$d", "%2$d 点: %1$s"));
        assert!(checks.accepts("%(name)s: 50%%", "50%% は %(name)s"));
        assert!(!checks.accepts("%*.*f", "%f"));
    }

    #[test]
    fn protects_brace_fields_and_escaped_braces() {
        let checks = FormatChecks {
            printf: false,
            braces: true,
        };
        assert!(!checks.accepts("Hello {}", "こんにちは"));
        assert!(!checks.accepts("{!r} {:d}", "{:d} {!r}"));
        assert!(checks.accepts("{name}: {total:{width}}", "{total:{width}} : {name}"));
        assert!(!checks.accepts("{{x}} {name}", "{x} {name}"));
        assert!(!checks.accepts("{name}", "{name"));
    }
}
