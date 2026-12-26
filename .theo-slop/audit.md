# Stage 1 review

Full source and test coverage at 980337aac1d5da652363b2cd0ed128680f678743 includes src/catalog.rs, src/error.rs, src/grammar.rs, src/main.rs, src/output.rs, src/placeholders.rs, src/po.rs, src/protect.rs, tests/cli.rs. All findings await independent verification.

No unconditional passes, slow fixed sleeps, victim sleeps or comments that merely restate code. Error constructors convert inputs and preserve distinct exit categories.

## 1. Bug at src/po.rs:121-123

Charset detection only matches literal lowercase charset= anywhere in the header. A dry run with Language set to ja and Content-Type set to text/plain; Charset=ISO-8859-1 exits 0 instead of 254. Parse the Content-Type parameters case-insensitively and isolate the value from following parameters.

## 2. Bug at src/main.rs:306-319

The batch limit only flushes a nonempty batch. An isolated call with one abcd string, size 20 and character cap 3 returns a four-character request. Reject oversized items before submission or explicitly define a soft cap.

## 3. Bug at src/placeholders.rs:90

Nested automatic fields with format specs escape the order check. For Python, `{a:{:d}} {b:{:d}}` and `{b:{:d}} {a:{:d}}` sort to identical signatures, but widths 1 and 4 bind to different names. Recognize automatic fields recursively.

## 4. Validation gap at src/main.rs:206-220

Sorting tags allows crossed nesting. The source `<b><i>x</i></b>` and result `<b><i>x</b></i>` compare equal. Check nesting separately while allowing whole elements to move.

## 5. Weak assertion at src/output.rs:215-219

The width test passes on zero or one output line because windows(2) is empty. Assert that both expected body lines exist before comparing widths. Unequal widths can still fail this test.

## 6. Duplicate execution at tests/cli.rs:105-114

The same failing check runs twice on one fixture. Use the same Output for JSON and exit status to verify both properties together.

## 7. Unused path and wrapper at src/output.rs:14-34, src/main.rs:638

The only Response constructor supplies text=None. The custom text override has no caller. Passing Value directly would retain all current formats.

## 8. Duplicate logic at src/po.rs:342-349,412-415

Flag inspection and fuzzy removal recognize #, and #= independently. Share prefix recognition so the reader and writer accept the same markers.

## 9. Duplicate logic at src/main.rs:356-365,386-396

Both operations construct PoFiles with the same path display conversion. A shared conversion would keep both reports consistent.
