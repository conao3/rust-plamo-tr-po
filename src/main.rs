mod catalog;
mod error;
mod grammar;
mod output;
mod placeholders;
mod po;
mod protect;

use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};
use std::os::unix::fs::MetadataExt;
use std::path::PathBuf;
use std::sync::mpsc;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, ensure};
use clap::{Args, CommandFactory, Parser, Subcommand, ValueEnum};
use plamo_tr::api::{Auth, Format, Options, Translator};
use plamo_tr::lang::{Direction, parse_language, resolve};
use regex::Regex;
use serde::Serialize;
use serde_json::Value;

use crate::catalog::Catalog;
use crate::output::OutputFormat;
use crate::placeholders::FormatChecks;
use crate::po::State;
use crate::protect::{Protected, protect};

#[derive(Parser)]
#[command(
    name = "plamo-tr-po",
    version,
    about = "Fill gettext PO files with translations from PLaMo Translate"
)]
struct Cli {
    /// Output format
    #[arg(long, global = true, help_heading = "Global Options", value_enum, default_value_t = OutputFormat::Json)]
    output: OutputFormat,
    /// Print debug logs to stderr
    #[arg(long, global = true, help_heading = "Global Options")]
    debug: bool,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Translate the entries of gettext PO files
    #[command(subcommand, name = "po-file")]
    PoFile(PoFileCommand),
}

#[derive(Subcommand)]
enum PoFileCommand {
    /// Translate untranslated entries, and fuzzy entries that carry the machine translation comment, in place.
    /// Fuzzy entries without the comment hold a human translation and are left for a person to review.
    /// Progress goes to stderr
    #[command(name = "translate-po-files")]
    TranslatePoFiles(Box<TranslatePoFilesArgs>),
    /// Validate and count entries without signing in, translating, or writing files
    #[command(name = "check-po-files")]
    CheckPoFiles(CheckPoFilesArgs),
}

#[derive(Args)]
struct CheckPoFilesArgs {
    /// PO files to check (space-separated)
    #[arg(long, num_args = 1.., required = true)]
    po_files: Vec<PathBuf>,

    /// Return an error if any active entry has an empty translation, including a plural form
    #[arg(long)]
    fail_on_untranslated: bool,
}

#[derive(Default, Serialize)]
#[serde(rename_all = "PascalCase")]
struct CheckPoFilesOutput {
    po_files: Vec<String>,
    translated_entry_count: usize,
    untranslated_entry_count: usize,
    fuzzy_entry_count: usize,
    plural_entry_count: usize,
    obsolete_block_count: usize,
}

#[derive(Args)]
struct TranslatePoFilesArgs {
    /// PO files to translate in place (space-separated)
    #[arg(long, num_args = 1.., required = true)]
    po_files: Vec<PathBuf>,

    /// Source language of the msgids (auto-detected when omitted)
    #[arg(long, value_parser = parse_language)]
    source_language: Option<&'static str>,

    /// Target language (the Language header of each file when omitted)
    #[arg(long, value_parser = parse_language)]
    target_language: Option<&'static str>,

    /// Markup of the msgids. With html, the contents of code, kbd, pre, samp, and var elements are not translated, and a translation that changes the tags is rejected
    #[arg(long, value_enum, default_value_t = MarkupArg::Plain)]
    format: MarkupArg,

    /// Number of msgids sent in one request
    #[arg(long, default_value_t = 20)]
    batch_size: usize,

    /// Upper bound on the characters sent in one request; a longer msgid is sent whole in its own request
    #[arg(long, default_value_t = 4000)]
    batch_chars: usize,

    /// Number of requests in flight
    #[arg(long, default_value_t = 4)]
    jobs: usize,

    /// Translate at most this many distinct msgids, then stop
    #[arg(long)]
    limit: Option<usize>,

    /// Write the files after this many seconds of work, and at the end
    #[arg(long, default_value_t = 60)]
    save_every: u64,

    /// JSON file with the apiKey and refreshToken of a PLaMo Translate login
    #[arg(long, env = "PLAMO_AUTH_FILE")]
    auth_file: Option<PathBuf>,

    /// Leave entries untranslated when one of their extracted comments (`#.`) matches this regular expression, such as `<pre>` for code examples
    #[arg(long, value_name = "REGEX", allow_hyphen_values = true)]
    skip_context: Option<Regex>,

    /// Only report how many entries would be translated
    #[arg(long, overrides_with = "no_dry_run")]
    dry_run: bool,

    /// Turn off --dry-run
    #[arg(long, overrides_with = "dry_run")]
    no_dry_run: bool,
}

#[derive(Default, Serialize)]
#[serde(rename_all = "PascalCase")]
struct TranslatePoFilesOutput {
    po_files: Vec<String>,
    dry_run: bool,
    pending_msgid_count: usize,
    pending_entry_count: usize,
    skipped_entry_count: usize,
    human_fuzzy_entry_count: usize,
    translated_msgid_count: usize,
    rejected_msgid_count: usize,
}

#[derive(Debug)]
struct TargetError(String);

impl std::fmt::Display for TargetError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl std::error::Error for TargetError {}

fn target_error(message: String) -> anyhow::Error {
    anyhow::Error::new(TargetError(message))
}

fn classify(error: anyhow::Error) -> error::Error {
    let message = format!("{error:#}");
    if error.chain().any(|cause| cause.is::<TargetError>()) {
        error::target(message)
    } else {
        error::other(message)
    }
}

#[derive(Clone, Copy, ValueEnum)]
enum MarkupArg {
    Plain,
    Html,
}

impl From<MarkupArg> for Format {
    fn from(markup: MarkupArg) -> Self {
        match markup {
            MarkupArg::Plain => Format::Plain,
            MarkupArg::Html => Format::Html,
        }
    }
}

struct Target {
    file: usize,
    entry: usize,
}

#[derive(Default)]
struct Pending {
    entries: Vec<Target>,
    checks: FormatChecks,
}

fn tags(text: &str) -> impl Iterator<Item = &str> {
    static TAG: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"</?[A-Za-z][A-Za-z0-9:-]*(?:[^<'">]|"[^"]*"|'[^']*')*>"#)
            .expect("valid tag regex")
    });
    TAG.find_iter(text).map(|tag| tag.as_str())
}

fn tag_signature(text: &str) -> Vec<&str> {
    let mut tags: Vec<&str> = tags(text).collect();
    tags.sort();
    tags
}

/// Elements that HTML closes implicitly at the end of their parent.
const OPTIONAL_END: &[&str] = &[
    "body", "caption", "colgroup", "dd", "dt", "head", "html", "li", "optgroup", "option", "p",
    "rp", "rt", "tbody", "td", "tfoot", "th", "thead", "tr",
];

/// Whether an element is closed only after an element around it, as in
/// `<b><i>x</b></i>`. Fragments with unpaired tags are not crossed.
fn has_crossed_tags(text: &str) -> bool {
    let mut open: Vec<String> = Vec::new();
    let mut cut: Vec<String> = Vec::new();
    for tag in tags(text) {
        let closing = tag.starts_with("</");
        let name = tag.trim_start_matches(['<', '/']);
        let end = name
            .find(|c: char| !c.is_ascii_alphanumeric() && !matches!(c, ':' | '-'))
            .unwrap_or(name.len());
        let name = name[..end].to_ascii_lowercase();
        if !closing {
            if !tag.ends_with("/>") {
                open.push(name);
            }
        } else if let Some(position) = open.iter().rposition(|opened| *opened == name) {
            cut.extend(
                open.drain(position..)
                    .skip(1)
                    .filter(|inner| !OPTIONAL_END.contains(&inner.as_str())),
            );
        } else if cut.contains(&name) {
            return true;
        }
    }
    false
}

fn acceptable(source: &str, translation: &str, format: Format) -> bool {
    !translation.trim().is_empty()
        && !translation.contains('\0')
        && (format == Format::Plain
            || (tag_signature(source) == tag_signature(translation)
                && (!has_crossed_tags(translation) || has_crossed_tags(source))))
}

fn preserve_edge_whitespace(source: &str, translation: &str) -> String {
    let trimmed = translation.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let leading_len = source.len() - source.trim_start().len();
    let leading = &source[..leading_len];
    let rest = &source[leading_len..];
    let trailing_len = rest.len() - rest.trim_end().len();
    let trailing = &rest[rest.len() - trailing_len..];
    format!("{leading}{trimmed}{trailing}")
}

fn finalize_translation(source: &str, raw: &str, format: Format) -> Option<String> {
    let translation = preserve_edge_whitespace(source, raw);
    acceptable(source, &translation, format).then_some(translation)
}

fn translate_one_batch(
    translate: &impl Fn(&[&str]) -> Result<Vec<String>>,
    inputs: &[(&str, FormatChecks)],
    format: Format,
) -> Result<Vec<Option<String>>> {
    let protected: Option<Vec<Protected>> =
        (format == Format::Html).then(|| inputs.iter().map(|(text, _)| protect(text)).collect());
    let texts: Vec<&str> = match &protected {
        Some(protected) => protected.iter().map(|value| value.text.as_str()).collect(),
        None => inputs.iter().map(|(text, _)| *text).collect(),
    };
    let translations = translate(&texts)?;
    ensure!(
        translations.len() == inputs.len(),
        "translator returned a different number of results"
    );
    Ok(inputs
        .iter()
        .zip(translations)
        .enumerate()
        .map(|(index, ((source, checks), raw))| {
            let raw = match &protected {
                Some(protected) => protected[index].restore(raw.trim())?,
                None => raw,
            };
            let translation = finalize_translation(source, &raw, format)?;
            checks.accepts(source, &translation).then_some(translation)
        })
        .collect())
}

fn translate_texts(
    translate: &impl Fn(&[&str]) -> Result<Vec<String>>,
    inputs: &[(&str, FormatChecks)],
    format: Format,
) -> Vec<(String, Option<String>)> {
    let mut results = Vec::with_capacity(inputs.len());
    match translate_one_batch(translate, inputs, format) {
        Ok(translations) => {
            for (&input, translation) in inputs.iter().zip(translations) {
                match translation {
                    Some(translation) => results.push((input.0.to_string(), Some(translation))),
                    None if inputs.len() > 1 => {
                        results.extend(translate_texts(translate, &[input], format));
                    }
                    None => {
                        eprintln!("rejected a translation that did not preserve the source format");
                        results.push((input.0.to_string(), None));
                    }
                }
            }
        }
        Err(_) if inputs.len() > 1 => {
            eprintln!("batch of {} failed; retrying one by one", inputs.len());
            for &input in inputs {
                results.extend(translate_texts(translate, &[input], format));
            }
        }
        Err(_) => {
            eprintln!("failed to translate one msgid");
            results.extend(inputs.iter().map(|(text, _)| (text.to_string(), None)));
        }
    }
    results
}

fn batches(texts: Vec<String>, size: usize, chars: usize) -> VecDeque<Vec<String>> {
    let mut batches = VecDeque::new();
    let mut current: Vec<String> = Vec::new();
    let mut current_chars = 0;
    for text in texts {
        let length = text.chars().count();
        if !current.is_empty() && (current.len() >= size || current_chars + length > chars) {
            batches.push_back(std::mem::take(&mut current));
            current_chars = 0;
        }
        current_chars += length;
        current.push(text);
    }
    if !current.is_empty() {
        batches.push_back(current);
    }
    batches
}

fn load_catalogs(paths: &[PathBuf]) -> Result<Vec<Catalog>> {
    let mut seen = HashSet::new();
    paths
        .iter()
        .map(|path| {
            let catalog = Catalog::open(path).map_err(|error| {
                target_error(format!("failed to load {}: {error:#}", path.display()))
            })?;
            let metadata = std::fs::metadata(&catalog.path).map_err(|error| {
                target_error(format!("failed to inspect {}: {error}", path.display()))
            })?;
            if !seen.insert((metadata.dev(), metadata.ino())) {
                return Err(target_error(format!(
                    "{} refers to a PO file already listed",
                    path.display()
                )));
            }
            Ok(catalog)
        })
        .collect()
}

/// Save every changed catalog even if one of them fails, then return the first error.
fn save_changed(files: &mut [Catalog], changed: &mut BTreeSet<usize>) -> Result<()> {
    let mut result = Ok(());
    for index in std::mem::take(changed) {
        result = result.and(files[index].save());
    }
    result
}

fn check_po_files(args: &CheckPoFilesArgs) -> Result<CheckPoFilesOutput> {
    let mut output = CheckPoFilesOutput {
        po_files: args
            .po_files
            .iter()
            .map(|path| path.display().to_string())
            .collect(),
        ..CheckPoFilesOutput::default()
    };
    for catalog in load_catalogs(&args.po_files)? {
        for entry in catalog.po.entries() {
            match entry.state() {
                State::Header | State::Trivia => continue,
                State::Obsolete => {
                    output.obsolete_block_count += 1;
                    continue;
                }
                State::Plural => output.plural_entry_count += 1,
                _ => {}
            }
            let fuzzy = entry.has_flag("fuzzy");
            let untranslated = entry.has_empty_translation();
            output.fuzzy_entry_count += usize::from(fuzzy);
            output.untranslated_entry_count += usize::from(untranslated);
            output.translated_entry_count += usize::from(!fuzzy && !untranslated);
        }
    }
    Ok(output)
}

fn translate_po_files(args: &TranslatePoFilesArgs) -> Result<TranslatePoFilesOutput> {
    let format = Format::from(args.format);
    let mut output = TranslatePoFilesOutput {
        po_files: args
            .po_files
            .iter()
            .map(|path| path.display().to_string())
            .collect(),
        dry_run: args.dry_run,
        ..TranslatePoFilesOutput::default()
    };

    let mut files = load_catalogs(&args.po_files)?;
    let mut targets: HashMap<&'static str, HashMap<String, Pending>> = HashMap::new();
    let mut order: Vec<(&'static str, Vec<String>)> = Vec::new();
    for (index, catalog) in files.iter().enumerate() {
        let file = &catalog.po;
        if let Some(charset) = file.charset()
            && !["UTF-8", "UTF8"]
                .iter()
                .any(|utf8| charset.eq_ignore_ascii_case(utf8))
        {
            return Err(target_error(format!(
                "{} declares a charset other than UTF-8; convert it with `msgconv -t UTF-8`",
                args.po_files[index].display()
            )));
        }
        let target = match (args.target_language, file.language()) {
            (Some(target), _) => target,
            (None, Some(language)) => parse_language(language).map_err(|_| {
                target_error(format!(
                    "{} has an unsupported Language header; pass --target-language",
                    args.po_files[index].display()
                ))
            })?,
            (None, None) => {
                return Err(target_error(format!(
                    "{} has no Language header; pass --target-language",
                    args.po_files[index].display()
                )));
            }
        };
        for (entry_index, entry) in file.entries().iter().enumerate() {
            let pending = match entry.state() {
                State::Untranslated => true,
                State::Fuzzy if entry.is_machine_translated() => true,
                State::Fuzzy => {
                    output.human_fuzzy_entry_count += 1;
                    false
                }
                _ => false,
            };
            if !pending {
                continue;
            }
            if let Some(skip) = &args.skip_context
                && entry
                    .extracted_comments()
                    .any(|comment| skip.is_match(comment))
            {
                output.skipped_entry_count += 1;
                continue;
            }
            let msgid = entry.msgid();
            let by_text = targets.entry(target).or_default();
            if !by_text.contains_key(msgid) {
                let position = match order.iter().position(|(language, _)| *language == target) {
                    Some(position) => position,
                    None => {
                        order.push((target, Vec::new()));
                        order.len() - 1
                    }
                };
                order[position].1.push(msgid.to_owned());
            }
            let pending = by_text.entry(msgid.to_owned()).or_default();
            pending.checks.include(entry);
            pending.entries.push(Target {
                file: index,
                entry: entry_index,
            });
        }
    }

    output.pending_msgid_count = order.iter().map(|(_, texts)| texts.len()).sum();
    output.pending_entry_count = targets
        .values()
        .flat_map(|t| t.values())
        .map(|target| target.entries.len())
        .sum();
    eprintln!(
        "{} distinct msgids in {} entries to translate; {} entries skipped by --skip-context; {} fuzzy entries with a human translation left as is",
        output.pending_msgid_count,
        output.pending_entry_count,
        output.skipped_entry_count,
        output.human_fuzzy_entry_count
    );
    if args.dry_run || args.limit == Some(0) || output.pending_msgid_count == 0 {
        return Ok(output);
    }

    let mut remaining = args.limit.unwrap_or(usize::MAX);
    let mut work = Vec::new();
    for (target, mut texts) in order {
        if remaining == 0 {
            break;
        }
        texts.truncate(remaining);
        remaining -= texts.len();
        let direction = match args.source_language {
            Some(source) => resolve(Some(source), Some(target), "")
                .map_err(|error| target_error(format!("{error:#}")))?,
            None => Direction {
                source: None,
                target,
            },
        };
        work.push((direction, texts));
    }

    let auth_file = args.auth_file.as_ref().context("auth file is required")?;
    let auth = Auth::load(auth_file).context("could not load the authentication file")?;
    let translator = Translator::sign_in(&auth)
        .map_err(|_| target_error("PLaMo Translate sign-in failed".into()))?;
    let mut translated = 0;
    let mut rejected = 0;
    for (direction, texts) in work {
        let target = direction.target;
        let options = Options {
            direction: &direction,
            format,
            writing_style: None,
        };
        let queue = Mutex::new(batches(texts, args.batch_size, args.batch_chars));
        let batch_count = queue.lock().unwrap().len();
        let (sender, receiver) = mpsc::channel::<Vec<(String, Option<String>)>>();
        let by_text = &targets[target];

        std::thread::scope(|scope| -> Result<()> {
            for _ in 0..args.jobs.min(batch_count) {
                let sender = sender.clone();
                let queue = &queue;
                let translator = &translator;
                let options = &options;
                scope.spawn(move || {
                    loop {
                        let Some(batch) = queue.lock().unwrap().pop_front() else {
                            return;
                        };
                        let inputs: Vec<_> = batch
                            .iter()
                            .map(|text| (text.as_str(), by_text[text].checks))
                            .collect();
                        let translate = |texts: &[&str]| translator.translate_batch(texts, options);
                        if sender
                            .send(translate_texts(&translate, &inputs, options.format))
                            .is_err()
                        {
                            return;
                        }
                    }
                });
            }
            drop(sender);

            let mut dirty = BTreeSet::new();
            let mut last_save = Instant::now();
            let mut done = 0;
            for results in receiver {
                done += 1;
                for (text, translation) in results {
                    let Some(translation) = translation else {
                        rejected += 1;
                        continue;
                    };
                    translated += 1;
                    for target in &by_text[&text].entries {
                        files[target.file]
                            .po
                            .entry_mut(target.entry)
                            .set_machine_translation(&translation);
                        dirty.insert(target.file);
                    }
                }
                if last_save.elapsed() >= Duration::from_secs(args.save_every) {
                    save_changed(&mut files, &mut dirty)?;
                    last_save = Instant::now();
                    eprintln!(
                        "{done}/{batch_count} batches into {target}; {translated} translated"
                    );
                }
            }
            save_changed(&mut files, &mut dirty)
        })?;
    }
    output.translated_msgid_count = translated;
    output.rejected_msgid_count = rejected;
    Ok(output)
}

fn to_value<T: Serialize>(value: &T) -> error::Result<Value> {
    serde_json::to_value(value).map_err(|error| error::other(error.to_string()))
}

fn run() -> error::Result<()> {
    let mut root = Cli::command();
    root.build();
    let argv = grammar::prepare(&root, std::env::args_os().collect())?;

    let cli = match Cli::try_parse_from(&argv) {
        Ok(cli) => cli,
        Err(error) => {
            let code = if error.use_stderr() { 252 } else { 0 };
            let _ = error.print();
            std::process::exit(code);
        }
    };

    let Command::PoFile(command) = cli.command;
    if cli.debug {
        eprintln!("debug: PO command parsed");
    }
    let (title, value, untranslated) = match command {
        PoFileCommand::TranslatePoFiles(args) => {
            if args.batch_size == 0 || args.batch_chars == 0 || args.jobs == 0 {
                return Err(error::parameter(
                    "--batch-size, --batch-chars, and --jobs must be at least 1",
                ));
            }
            if args.auth_file.is_none() && !args.dry_run && args.limit != Some(0) {
                return Err(error::parameter(
                    "pass --auth-file or set PLAMO_AUTH_FILE (or use --dry-run)",
                ));
            }
            (
                "TranslatePoFiles",
                to_value(&translate_po_files(&args).map_err(classify)?)?,
                0,
            )
        }
        PoFileCommand::CheckPoFiles(args) => {
            let summary = check_po_files(&args).map_err(classify)?;
            let untranslated = if args.fail_on_untranslated {
                summary.untranslated_entry_count
            } else {
                0
            };
            ("CheckPoFiles", to_value(&summary)?, untranslated)
        }
    };
    print!("{}", output::render(title, &value, cli.output)?);
    if untranslated != 0 {
        return Err(error::target(format!(
            "{untranslated} active entries have empty translations"
        )));
    }
    Ok(())
}

fn main() {
    let code = match run() {
        Ok(()) => 0,
        Err(error) => {
            eprintln!("error: {error}");
            error.exit_code()
        }
    };
    std::process::exit(code);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tag_signature_allows_reordering_but_preserves_attributes() {
        assert_eq!(
            tag_signature(
                r#"Type <kbd class="kbd">C-x</kbd> in <a title="x > y" href="x.html">Files</a>"#
            ),
            tag_signature(
                r#"<a title="x > y" href="x.html">ファイル</a>で<kbd class="kbd">C-x</kbd>と入力"#
            )
        );
        assert_ne!(tag_signature("<code>a</code>"), tag_signature("a"));
        assert_ne!(
            tag_signature(r#"<a href="x">x</a>"#),
            tag_signature(r#"<a href="y">x</a>"#)
        );
    }

    #[test]
    fn rejects_empty_or_tag_changing_translations() {
        assert!(acceptable("<b>x</b>", "<b>エックス</b>", Format::Html));
        assert!(!acceptable("<b>x</b>", "エックス", Format::Html));
        assert!(acceptable("<b>x</b>", "エックス", Format::Plain));
        assert!(!acceptable("x", "  ", Format::Plain));
    }

    #[test]
    fn rejects_crossed_tags_but_keeps_movable_and_partial_markup() {
        let accepts = |source, translation| acceptable(source, translation, Format::Html);
        assert!(!accepts("<b><i>x</i></b>", "<b><i>x</b></i>"));
        assert!(!accepts("<p><B>x</b></p>", "<p><B>x</p></b>"));
        for (source, translation) in [
            ("<b>a</b><i>b</i>", "<i>b</i><b>a</b>"),
            ("<b><i>x</i></b>", "<i><b>x</b></i>"),
            ("<b>a<br>b<img/></b>", "<b>b<img/>a<br></b>"),
            ("<ul><li>a<li>b</ul>", "<ul><li>b<li>a</ul>"),
            ("</li><ul><li>a</ul>", "<ul><li>a</ul></li>"),
            ("</b> x <i>", "<i> x </b>"),
            ("<b><i>x</b></i>", "<b><i>y</b></i>"),
        ] {
            assert!(accepts(source, translation), "{translation}");
        }
    }

    #[test]
    fn retries_a_wrong_length_batch_and_keeps_one_result_per_input() {
        let inputs = [
            ("one", FormatChecks::default()),
            ("two", FormatChecks::default()),
        ];
        let fake = |texts: &[&str]| match texts {
            ["one", "two"] => Ok(vec!["wrong-length-response".to_owned()]),
            ["one"] => Ok(vec!["一".to_owned()]),
            ["two"] => Ok(Vec::new()),
            _ => unreachable!(),
        };
        let results = translate_texts(&fake, &inputs, Format::Plain);
        assert_eq!(
            results,
            [
                ("one".to_owned(), Some("一".to_owned())),
                ("two".to_owned(), None)
            ]
        );
    }

    #[test]
    fn validates_gettext_placeholders_after_restoring_html() {
        let catalog =
            crate::po::PoFile::parse("#, c-format\nmsgid \"<code>%s</code>: %d\"\nmsgstr \"\"\n")
                .unwrap();
        let mut checks = FormatChecks::default();
        checks.include(&catalog.entries()[0]);
        let source = catalog.entries()[0].msgid();
        let good = |texts: &[&str]| {
            assert_eq!(texts, ["<x-0/>: %d"]);
            Ok(vec!["<x-0/> は %d".to_owned()])
        };
        let bad = |_: &[&str]| Ok(vec!["<x-0/> は %s".to_owned()]);
        assert_eq!(
            translate_one_batch(&good, &[(source, checks)], Format::Html).unwrap(),
            [Some("<code>%s</code> は %d".to_owned())],
        );
        assert_eq!(
            translate_one_batch(&bad, &[(source, checks)], Format::Html).unwrap(),
            [None]
        );
    }

    #[test]
    fn a_failed_save_does_not_discard_other_catalogs() {
        let directory =
            std::env::temp_dir().join(format!("plamo-tr-po-save-{}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        let paths = ["edited.po", "other.po"].map(|name| directory.join(name));
        for path in &paths {
            std::fs::write(path, "msgid \"Test\"\nmsgstr \"\"\n").unwrap();
        }
        let mut files = load_catalogs(&paths).unwrap();
        for file in &mut files {
            file.po.entry_mut(0).set_machine_translation("テスト");
        }
        std::fs::write(&paths[0], "manual edit").unwrap();
        let result = save_changed(&mut files, &mut BTreeSet::from([0, 1]));
        let saved = paths.map(|path| std::fs::read_to_string(path).unwrap());
        std::fs::remove_dir_all(&directory).unwrap();
        assert!(format!("{:#}", result.unwrap_err()).contains("edited.po"));
        assert_eq!(saved[0], "manual edit");
        assert_eq!(saved[1], files[1].po.to_text());
    }

    #[test]
    fn splits_batches_by_count_and_characters() {
        let texts: Vec<String> = ["aaaa", "bb", "cccc", "d", "e"].map(String::from).into();
        let sizes: Vec<usize> = batches(texts, 3, 6).iter().map(Vec::len).collect();
        assert_eq!(sizes, [2, 3]);
        let texts = ["a", "bbbb", "c"].map(String::from);
        assert_eq!(batches(texts.to_vec(), 20, 3), texts.map(|text| vec![text]));
    }

    #[test]
    fn keeps_trailing_newline_of_msgid() {
        assert_eq!(
            finalize_translation("Hello\n", "こんにちは", Format::Plain).as_deref(),
            Some("こんにちは\n")
        );
        assert_eq!(
            finalize_translation("Hello\n", "こんにちは\n\n", Format::Plain).as_deref(),
            Some("こんにちは\n")
        );
        assert_eq!(
            finalize_translation("\n  Hello\n", "こんにちは", Format::Plain).as_deref(),
            Some("\n  こんにちは\n")
        );
        assert_eq!(
            finalize_translation("<b>Hello</b>\n", "<b>こんにちは</b>", Format::Html).as_deref(),
            Some("<b>こんにちは</b>\n")
        );
        assert_eq!(finalize_translation("Hello\n", "   ", Format::Plain), None);
    }
}
