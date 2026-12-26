use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::Value;

struct Fixture(PathBuf);

impl Fixture {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let root = Path::new(env!("CARGO_TARGET_TMPDIR"));
        fs::create_dir_all(root).unwrap();
        loop {
            let path = root.join(format!(
                "po-cli-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            match fs::create_dir(&path) {
                Ok(()) => return Self(path),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => panic!("cannot create fixture: {error}"),
            }
        }
    }

    fn catalog(&self, text: &str) -> PathBuf {
        let path = self.0.join("sample.po");
        fs::write(&path, text).unwrap();
        path
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn run(operation: &str, path: &Path, options: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_plamo-tr-po"))
        .env_remove("PLAMO_AUTH_FILE")
        .args(["po-file", operation, "--po-files"])
        .arg(path)
        .args(options)
        .output()
        .unwrap()
}

fn json(output: &Output) -> Value {
    assert!(
        !output.stdout.is_empty(),
        "missing report: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}

const CATALOG: &str = r###"msgid ""
msgstr "Language: ja\n"

msgctxt "noun"
msgid "Open"
msgstr ""
msgctxt "verb"
msgid "Open"
msgstr ""
#, fuzzy
msgid "Review"
msgstr "要確認"

# Machine-translated by PLaMo Translate.
#, c-format, fuzzy
msgid "See %s"
msgstr "%s を参照"

msgid "Complete"
msgstr "完了"
msgid "%d file"
msgid_plural "%d files"
msgstr[0] "%d 個"
msgstr[1] ""

#~ msgid "Removed"
#~ msgstr "削除済み"
"###;

#[test]
fn check_reports_counts_and_optional_error_without_mutating_source() {
    let fixture = Fixture::new();
    let text = CATALOG.replace('\n', "\r\n");
    let text = text.trim_end_matches("\r\n");
    let path = fixture.catalog(text);

    let checked = run("check-po-files", &path, &[]);
    assert_eq!(checked.status.code(), Some(0));
    let report = json(&checked);
    assert_eq!(report["TranslatedEntryCount"], 1);
    assert_eq!(report["UntranslatedEntryCount"], 3);
    assert_eq!(report["FuzzyEntryCount"], 2);
    assert_eq!(report["PluralEntryCount"], 1);
    assert_eq!(report["ObsoleteBlockCount"], 1);
    let failed = run("check-po-files", &path, &["--fail-on-untranslated"]);
    assert_eq!(report, json(&failed));
    assert_eq!(failed.status.code(), Some(254));
    assert_eq!(fs::read_to_string(path).unwrap(), text);
    assert_eq!(fs::read_dir(&fixture.0).unwrap().count(), 1);
}

#[test]
fn check_requires_no_language_header_while_translation_still_does() {
    let fixture = Fixture::new();
    let path = fixture.catalog("msgid \"Hello\"\nmsgstr \"こんにちは\"");
    assert_eq!(
        run("check-po-files", &path, &["--fail-on-untranslated"])
            .status
            .code(),
        Some(0)
    );
    assert_eq!(
        run("translate-po-files", &path, &["--dry-run"])
            .status
            .code(),
        Some(254)
    );
}

#[test]
fn dry_run_and_zero_limit_never_require_auth_or_modify_the_catalog() {
    let fixture = Fixture::new();
    let path = fixture.catalog(CATALOG);
    for options in [&["--dry-run"][..], &["--limit", "0"]] {
        let output = run("translate-po-files", &path, options);
        assert_eq!(output.status.code(), Some(0));
        let report = json(&output);
        assert_eq!(report["PendingMsgidCount"], 2);
        assert_eq!(report["PendingEntryCount"], 3);
        assert_eq!(report["HumanFuzzyEntryCount"], 1);
        assert_eq!(report["TranslatedMsgidCount"], 0);
        assert_eq!(fs::read_to_string(&path).unwrap(), CATALOG);
    }
}

#[test]
fn errors_are_categorized_without_echoing_catalog_content() {
    let fixture = Fixture::new();
    let path = fixture.catalog("msgid \"example-content-must-not-leak\"");
    let malformed = run("check-po-files", &path, &[]);
    let stderr = String::from_utf8(malformed.stderr).unwrap();
    assert_eq!(malformed.status.code(), Some(254));
    assert!(stderr.contains("line 1"));
    assert!(!stderr.contains("example-content-must-not-leak"));
    let invalid = run(
        "translate-po-files",
        &path,
        &["--dry-run", "--batch-chars", "0"],
    );
    assert_eq!(invalid.status.code(), Some(252));
}

#[test]
fn duplicate_paths_are_rejected_even_through_a_symlink() {
    let fixture = Fixture::new();
    let path = fixture.catalog(CATALOG);
    let alias = fixture.0.join("alias.po");
    std::os::unix::fs::symlink(&path, &alias).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_plamo-tr-po"))
        .env_remove("PLAMO_AUTH_FILE")
        .args(["po-file", "check-po-files", "--po-files"])
        .args([path, alias])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(254));
    assert!(String::from_utf8_lossy(&output.stderr).contains("already listed"));
}

#[test]
fn trailing_help_uses_the_command_grammar() {
    let output = Command::new(env!("CARGO_BIN_EXE_plamo-tr-po"))
        .args(["po-file", "check-po-files", "help"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(0));
    assert!(String::from_utf8_lossy(&output.stdout).contains("--fail-on-untranslated"));
}

#[test]
fn translation_requires_a_utf8_charset_declaration() {
    let fixture = Fixture::new();
    for (content_type, code) in [
        ("Content-Type: text/plain; charset=UTF-8; format=flowed", 0),
        ("Content-Type: text/plain; charset=utf8", 0),
        ("Content-Type: text/plain; Charset=ISO-8859-1", 254),
        ("Content-Type: text/plain; charset=CHARSET", 254),
    ] {
        let path = fixture.catalog(&format!(
            "msgid \"\"\nmsgstr \"\"\n\"{content_type}\\n\"\n\"Language: ja\\n\"\n\nmsgid \"Open\"\nmsgstr \"\"\n"
        ));
        let output = run("translate-po-files", &path, &["--dry-run"]);
        assert_eq!(output.status.code(), Some(code), "{content_type}");
    }
}
