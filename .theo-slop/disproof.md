# Stage 2 independent disproof

Auditor commit `ecd211ab9389d3f1eee7dbf4a8139149945cd547`

Survived 7 / Disproved 2 / Vetoed 0

The nine numbered audit findings are counted separately from the two supplementary leads. The crate ships a binary only. Preserve commands, flags, file expansion, help, output formats, report keys, stream routing, exit codes and PO preservation. No sleep calls in source or tests and no timeout victims to shorten. Verification used source and caller inspection, isolated Rust probes and Python formatting. No full Cargo run or live translation.

## Audit findings

### 1. Charset declaration (survived)

src/po.rs:113-123, src/main.rs:403-414, tests/cli.rs:197-211

The header search requires literal lowercase charset= anywhere. Charset=ISO-8859-1 produces None and bypasses the target error before dry run. Conversely charset=UTF-8; format=flowed yields UTF-8; and fails. The CLI test varies only the value. Scope parsing to Content-Type parameters, handle case and quoted values, preserve absent declarations and both UTF-8 aliases.

### 2. Oversized singleton (survived)

src/main.rs:110-112,306-322,519-540,610-614,756-760

Help promises an upper bound. The CLI checks positivity only. The extracted batches function queued abcd with size 20 and cap 3. Even after flushing a previous batch the push is unconditional. Plain mode forwards it unchanged. The test covers only items that fit. Preserve complete msgids and make the oversized policy explicit before changing rejection behavior.

### 3. Nested automatic fields (survived)

src/placeholders.rs:16-28,53-100,133-147, src/main.rs:264-266,461-463

The extracted brace_signature gives equal signatures for {a:{:d}} {b:{:d}} and its reversal. Neither named token contains literal {}. Python format(1,4,a='A',b='B') pads B first and A after reversal. The python-brace-format check thus accepts changed bindings. Keep the existing freedom to reorder fully named widths.

### 4. Crossed HTML (survived)

src/main.rs:206-220,245-266,663-685, src/protect.rs:6

Neither b nor i is masked. <b><i>x</i></b> and <b><i>x</b></i> give identical sorted tags and the latter passes validation with default checks. Crossing explicit pairs breaks valid markup. Limit any fix to demonstrated invalid crossings. Preserve sibling movement, void tags, optional ends and existing fragment support.

### 5. Vacuous width assertion (survived)

src/output.rs:145-158,215-219

An empty table or title alone produces no adjacent pairs, so all succeeds. Even equal-width borders without the body pass. Require separate rows containing 本文 and ab before comparing widths. The existing assertion does catch unequal widths.

### 6. Repeated CLI process (survived)

tests/cli.rs:42-59,91-117, src/main.rs:623-644

Both failing calls launch the same binary with identical options and unchanged input. The command prints its report before returning 254. One Output supports both assertions, eliminating exactly one process. Keep the successful control and file integrity checks. No suite timing claim.

### 7. Unused text override (survived)

src/output.rs:14-40, src/main.rs:25,638, Cargo.toml

The only constructor always passes None for both operations. Text always uses the generic formatter. JSON and table read only value. Tests call the formatters directly. Response lives in a private binary module with no library target. Only the unreachable override and internal plumbing qualify. Preserve every CLI format and field.

### 8. Flag prefixes (disproved)

src/po.rs:342-349,407-425,439-456,674-735

Both paths trim leading space and recognize #, and #= using shared split_flags. The writer separately retains spelling and line endings. Existing cases cover both markers. No divergence or measurable benefit justifies another helper.

### 9. Report paths (disproved)

src/main.rs:356-365,386-396,623-638

Both reports already collect path.display().to_string() in argument order. Neither changes encoding or ordering independently. A helper would only relocate a short conversion. Keep PoFiles stable.

## Supplementary leads

### 10wh. HTML masking stress case (survived)

src/protect.rs:47-99, src/main.rs:245-250

Only a literal </ can lead to a closing tag. With none, element_end repeatedly scans suffixes without masking anything. An in-memory variant evaluated text.contains("</") once before the loop and guarded the protected-name lookup. Optimized rustc 1.101.0, edition 2024, 2000 consecutive <code> openings, 12 alternating AB/BA pairs, black_box inputs and results including drop. Minimum 710.9x, median 1185.4x. Mask and restore agreed on the stress case, self-closing pre, literal placeholder with kbd, mixed closed and open tags, nested openings and mixed case. Only this malformed-input win qualifies. A stray closing delimiter disables the shortcut. No general CLI gain established.

### ci. CI cache (disproved)

.github/workflows/ci.yml, Makefile, flake.nix, .github/workflows/actions.lock

The 47.31 s cold and 0.245 s warm local Cargo samples omit cache transfers, Clippy warmup and isolated Nix packaging. No Actions speedup is established. The two build paths have distinct purposes. Action tags match the lock. No workflow change qualifies.

Paired nanosecond samples are in disproof.json.

WORKFLOW_ACTIONS_LOCK_NEEDED: no
