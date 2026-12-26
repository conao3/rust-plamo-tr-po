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
/// xgettext writes the C99 `<inttypes.h>` macros as `%<PRIu64>`.
fn printf_signature(text: &str) -> (Vec<&str>, Vec<&str>) {
    static SPEC: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"%%|%(?:[1-9][0-9]*\$|\([^)]+\))?[-+ #0'I]*(?:\*(?:[1-9][0-9]*\$)?|[0-9]+)?(?:\.(?:\*(?:[1-9][0-9]*\$)?|[0-9]*))?(?:<PRI[diouxX](?:(?:LEAST|FAST)?(?:8|16|32|64)|MAX|PTR)>|(?:hh|ll|[hljztLq])?[diouxXfFeEgGaAcCsSpnrmbDOU@])",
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

/// Starts of Python replacement fields that take the next positional argument.
const AUTOMATIC: [&str; 3] = ["{}", "{:", "{!"];

/// Handle Python replacement fields and escaped braces, including nested
/// format specifiers. Keep auto-numbered arguments in order, including those
/// of a field nested in the format specifier of a named field.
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
                let nested = token[1..].replace("{{", "");
                if AUTOMATIC
                    .iter()
                    .any(|field| token.starts_with(field) || nested.contains(field))
                {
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
    fn protects_inttypes_macros() {
        let checks = FormatChecks {
            printf: true,
            braces: false,
        };
        assert!(checks.accepts("Copied %<PRIu64> bytes", "%<PRIu64> バイトをコピー"));
        assert!(!checks.accepts("Copied %<PRIu64> bytes", "バイトをコピー"));
        assert!(!checks.accepts(
            "%<PRIuMAX> of %5<PRIdLEAST32>",
            "%5<PRIdLEAST32> / %<PRIuMAX>"
        ));
        assert!(checks.accepts("%1$<PRIuPTR> of %2$s", "%2$s の %1$<PRIuPTR>"));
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
        for nested in ["{}", "{:d}", "{!s}"] {
            let (a, b) = (format!("{{a:{nested}}}"), format!("{{b:{nested}}}"));
            assert!(checks.accepts(&format!("{a} {b}"), &format!("{a}{b}")));
            assert!(!checks.accepts(&format!("{a} {b}"), &format!("{b} {a}")));
        }
        assert!(checks.accepts("{a:{w:d}} {b:{w!s}}", "{b:{w!s}} {a:{w:d}}"));
        assert!(checks.accepts("{a:{{:}}} {b}", "{b} {a:{{:}}}"));
        assert!(!checks.accepts("{{x}} {name}", "{x} {name}"));
        assert!(!checks.accepts("{name}", "{name"));
    }
}
