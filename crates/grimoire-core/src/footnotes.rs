//! Markdown contextual footnote parser and validator.
//! Detects `[^label]` inline references and `[^label]: ...` definitions.
use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};
use std::collections::{HashMap, HashSet};
use std::ops::Range;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FootnoteRef {
    pub label: String,
    pub offset: usize,
    /// Exclusive original UTF-8 source end, including the closing bracket.
    pub end_offset: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FootnoteDef {
    pub label: String,
    pub content: String,
    pub line_number: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FootnoteAnalysis {
    pub references: Vec<FootnoteRef>,
    pub definitions: HashMap<String, FootnoteDef>,
    pub missing_definitions: Vec<String>,
    pub unused_definitions: Vec<String>,
    pub duplicate_definitions: Vec<String>,
    /// All original definition ranges, including duplicates, for caret lookup.
    pub definition_ranges: Vec<(String, Range<usize>)>,
}

#[cfg(test)]
thread_local! {
    /// How much was read to number the lines.
    static COUNTED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

pub fn analyze_footnotes(markdown: &str) -> FootnoteAnalysis {
    let mut analysis = FootnoteAnalysis::default();
    let mut visible: Vec<Range<usize>> = Vec::new();
    let mut code = false;
    // The line of the last definition, and where that was.
    let (mut line, mut counted) = (1, 0);
    // Without the private notes: a definition inside a non-exported comment
    // cannot satisfy a public reference. Every place below is one in `parsed`
    // until it goes into the analysis.
    let public = crate::notes::Public::of(markdown);
    let parsed = public.text.as_str();
    for (event, range) in Parser::new_ext(parsed, Options::ENABLE_FOOTNOTES).into_offset_iter() {
        match event {
            Event::Start(Tag::CodeBlock(_)) => code = true,
            Event::End(TagEnd::CodeBlock) => code = false,
            Event::Start(Tag::FootnoteDefinition(label)) => {
                let key = normalize(&label);
                // To the end of its last line, with a private note there. One on
                // the next line isn't part of it.
                let last = range.start + parsed[range.clone()].trim_end().len();
                let mut end = match parsed[last..range.end].find('\n') {
                    Some(n) => public.start(last + n) + 1,
                    None => public.start(range.end),
                };
                // That note can go on over more lines. They belong to it too,
                // unless other words stand behind its end.
                if public.in_a_note(end - 1) {
                    let ends = parsed[last..].match_indices('\n').map(|(n, _)| last + n);
                    let mut ends = ends.filter(|&n| !public.in_a_note(public.start(n)));
                    let (shut, after) = (ends.next())
                        .map_or((parsed.len(), markdown.len()), |n| (n, public.start(n) + 1));
                    if parsed[last..shut].trim().is_empty() {
                        end = after;
                    }
                }
                analysis
                    .definition_ranges
                    .push((key.clone(), public.start(range.start)..end));
                // Use the offset-preserving public source. A private note may
                // cross a definition boundary; slicing original text first and
                // then stripping notes can expose its unmatched trailing half.
                let raw = &parsed[range.clone()];
                let content = raw
                    .find("]:")
                    .map_or("", |at| &raw[at + 2..])
                    .trim()
                    .to_string();
                #[cfg(test)]
                COUNTED.set(COUNTED.get() + range.start - counted);
                let above = &parsed.as_bytes()[counted..range.start];
                line += above.iter().filter(|b| **b == b'\n').count();
                counted = range.start;
                let definition = FootnoteDef {
                    label: label.to_string(),
                    content,
                    line_number: line,
                };
                match analysis.definitions.entry(key) {
                    std::collections::hash_map::Entry::Occupied(entry) => {
                        analysis.duplicate_definitions.push(entry.key().clone());
                    }
                    std::collections::hash_map::Entry::Vacant(entry) => {
                        entry.insert(definition);
                    }
                }
            }
            Event::FootnoteReference(label) => analysis.references.push(FootnoteRef {
                label: label.to_string(),
                offset: public.start(range.start),
                end_offset: public.end(range.end),
            }),
            Event::Text(_) if !code => {
                if let Some(last) = visible.last_mut().filter(|last| last.end == range.start) {
                    last.end = range.end;
                } else {
                    visible.push(range);
                }
            }
            _ => {}
        }
    }
    // The maintained GFM parser renders undefined references as literal Text.
    // Inspect only those source Text ranges, never code, HTML or link targets.
    for range in visible {
        let raw = &parsed[range.clone()];
        let mut at = 0;
        while let Some(relative) = raw[at..].find("[^") {
            let start = at + relative;
            let Some(end) = raw[start + 2..].find(']').map(|n| start + 2 + n) else {
                break;
            };
            at = end + 1;
            let absolute = range.start + start;
            let slashes = parsed.as_bytes()[..absolute]
                .iter()
                .rev()
                .take_while(|b| **b == b'\\')
                .count();
            if slashes % 2 == 1 {
                continue;
            }
            let label = &raw[start + 2..end];
            if label.is_empty() || label.chars().any(|c| c == '\n' || c == '\r' || c == '[') {
                continue;
            }
            analysis.references.push(FootnoteRef {
                label: label.into(),
                offset: public.start(absolute),
                end_offset: public.end(range.start + end + 1),
            });
        }
    }
    analysis.references.sort_by_key(|r| r.offset);
    analysis.references.dedup_by_key(|r| r.offset);
    for reference in &analysis.references {
        let key = normalize(&reference.label);
        if !analysis.definitions.contains_key(&key) && !analysis.missing_definitions.contains(&key)
        {
            analysis.missing_definitions.push(key);
        }
    }
    let used: HashSet<String> = (analysis.references.iter())
        .map(|r| normalize(&r.label))
        .collect();
    for label in analysis.definitions.keys() {
        if !used.contains(label) {
            analysis.unused_definitions.push(label.clone());
        }
    }
    analysis.unused_definitions.sort();
    analysis.duplicate_definitions.sort();
    analysis.duplicate_definitions.dedup();
    analysis
}

pub(crate) fn normalize(label: &str) -> String {
    label
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

/// An undoable source edit's proposed content and the new definition's caret.
///
/// This is a pure transformation. The caller decides whether the active
/// editor is writable and applies it as one editor undo step; no file I/O.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewFootnote {
    pub markdown: String,
    pub label: String,
    /// Zero-based character coordinates (not UTF-8 byte offsets).
    pub cursor_line: usize,
    pub cursor_column: usize,
}

/// Place a new reference at a UTF-8 source boundary and append its matching
/// Markdown definition. Existing labels and scene prose are left untouched.
///
/// A reference inside code, a URL or a private note is refused instead of
/// creating a misleading "new footnote" whose reference is invisible.
pub fn insert_footnote(markdown: &str, offset: usize) -> anyhow::Result<NewFootnote> {
    anyhow::ensure!(
        markdown.len() <= 2 * 1024 * 1024,
        "scene is too large for the footnote insertion preview"
    );
    anyhow::ensure!(
        offset <= markdown.len() && markdown.is_char_boundary(offset),
        "footnote insertion requires a valid UTF-8 caret position"
    );
    let current = analyze_footnotes(markdown);
    anyhow::ensure!(
        current.references.len() + current.definitions.len() <= 2048,
        "too many existing footnotes for safe automatic numbering"
    );
    let occupied: std::collections::HashSet<String> = current
        .references
        .iter()
        .map(|r| normalize(&r.label))
        .chain(current.definitions.keys().cloned())
        .collect();
    let label = (1..=10_000)
        .map(|i| format!("fn-{i}"))
        .find(|label| !occupied.contains(label))
        .ok_or_else(|| anyhow::anyhow!("no unused footnote label is available"))?;
    let reference = format!("[^{label}]");
    let mut body = String::with_capacity(markdown.len() + reference.len() * 2 + 8);
    body.push_str(&markdown[..offset]);
    body.push_str(&reference);
    body.push_str(&markdown[offset..]);
    let sep = if body.ends_with("\n\n") {
        ""
    } else if body.ends_with('\n') {
        "\n"
    } else {
        "\n\n"
    };
    body.push_str(sep);
    let definition = format!("[^{label}]: ");
    body.push_str(&definition);
    // Both ends must be visible to the maintained parser. A public caret can
    // precede an unclosed code fence/private note/HTML block at EOF, which
    // would swallow an appended definition. Check its exact source line too.
    let parsed = analyze_footnotes(&body);
    anyhow::ensure!(
        parsed
            .references
            .iter()
            .any(|r| normalize(&r.label) == label && r.offset == offset),
        "the cursor is inside markup that does not support a footnote reference"
    );
    anyhow::ensure!(
        parsed
            .definitions
            .get(&label)
            .is_some_and(|d| d.line_number == body.split('\n').count()),
        "the document ending hides the new footnote definition; close its markup first"
    );
    Ok(NewFootnote {
        cursor_line: body.split('\n').count() - 1,
        cursor_column: definition.chars().count(),
        markdown: body,
        label,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A private note is as good as not there, also where a line starts with it.
    /// A private note can go on past the line that it began in.
    #[test]
    fn a_footnotes_place_has_all_of_a_private_note_in_it() {
        for (note, rest) in [
            ("[^a]: Note. %%private\nstill private%%\n", "\nPublic."),
            ("[^a]: Note. %%private\n\nstill%% %%b%%\n", "%%c%%\n"),
            ("[^a]: Note. %%private\n\nstill%%", ""),
            ("[^a]: Note. %%private%%\n", "%%b\nc%%\n"),
            // These words aren't the footnote's.
            ("[^a]: Note. %%private\n", "\nstill%% Public.\n"),
        ] {
            let text = format!("Text.[^a]\n\n{note}{rest}");
            let found = analyze_footnotes(&text);
            let (_, at) = &found.definition_ranges[0];
            assert_eq!(&text[at.clone()], note, "{text}");
        }
    }

    #[test]
    fn a_line_that_starts_with_a_private_note_has_footnotes() {
        for start in [
            "%%check%%",
            "%%check%% ",
            "- %%check%%",
            "> %%check%% ",
            "%%a%%%%bc%%",
        ] {
            let line = format!("{start}The lamp");
            let made = insert_footnote(&line, line.len()).unwrap();
            assert_eq!(made.markdown, format!("{line}[^fn-1]\n\n[^fn-1]: "));
            let caret = start.len();
            let made = insert_footnote(&line, caret).unwrap();
            let found = analyze_footnotes(&made.markdown).references;
            assert_eq!((found[0].offset, found[0].end_offset), (caret, caret + 7));
        }
        // Code stays code.
        assert!(insert_footnote("    The lamp", 12).is_err());
        assert!(insert_footnote("%%a%%    The lamp", 17).is_err());
    }

    #[test]
    fn places_around_private_notes_are_those_in_the_scene() {
        let text = "%%long note%%One[^a]%%n%% two.\n\n%%over\ntwo lines%%[^a]: First. %%why%%\n%%next%%\n\n[^b]: Last.%%end%%";
        let found = analyze_footnotes(text);
        let at = text.find("[^a]").unwrap();
        assert_eq!(found.references.len(), 1);
        let one = &found.references[0];
        assert_eq!((one.offset, one.end_offset), (at, at + 4));
        let (first, last) = (&found.definitions["a"], &found.definitions["b"]);
        assert_eq!((first.line_number, first.content.as_str()), (4, "First."));
        assert_eq!((last.line_number, last.content.as_str()), (7, "Last."));
        let of = |n: usize| text[found.definition_ranges[n].1.clone()].trim_end();
        assert_eq!(of(0), "[^a]: First. %%why%%");
        assert_eq!(of(1), "[^b]: Last.%%end%%");
    }

    #[test]
    fn maintained_markdown_context_excludes_code_escapes_links_and_private_definitions() {
        let text = "`[^inline]` \\[^escaped] [link](https://example.invalid/[^url])\n\n```\n[^fenced]\n[^not-a-definition]: code\n```\n\nActual[^actual]. %% [^actual]: private %%\n";
        let analysis = analyze_footnotes(text);
        assert_eq!(
            analysis
                .references
                .iter()
                .map(|r| r.label.as_str())
                .collect::<Vec<_>>(),
            vec!["actual"]
        );
        assert_eq!(analysis.missing_definitions, vec!["actual"]);
        assert!(analysis.definitions.is_empty());
    }
    #[test]
    fn multiline_definitions_case_matching_and_duplicate_labels_are_reviewed() {
        let text = "Claim[^Source].\n\n[^source]: First paragraph.\n\n    Continued λ paragraph.\n\n[^source]: Duplicate.\n";
        let analysis = analyze_footnotes(text);
        assert!(analysis.missing_definitions.is_empty());
        assert!(analysis.unused_definitions.is_empty());
        assert_eq!(analysis.duplicate_definitions, vec!["source"]);
        assert!(
            analysis.definitions["source"]
                .content
                .contains("Continued λ paragraph.")
        );
        for r in analysis.references {
            assert!(text.is_char_boundary(r.offset));
        }
    }

    #[test]
    fn quick_insert_uses_unique_labels_preserves_unicode_and_is_undoable() {
        use crate::editor::Editor;
        let source = "λ introduction.\n\nAnother thought[^FN-1].\n\n[^fn-1]: Prior note.";
        let caret = "λ".len(); // byte boundary after one two-byte code point
        let inserted = insert_footnote(source, caret).unwrap();
        assert_eq!(inserted.label, "fn-2");
        assert!(inserted.markdown.starts_with("λ[^fn-2] introduction."));
        assert!(inserted.markdown.contains("[^fn-1]: Prior note."));
        let analysis = analyze_footnotes(&inserted.markdown);
        assert_eq!(analysis.references.len(), 2);
        assert!(analysis.definitions.contains_key("fn-1"));
        let mut editor = Editor::from_text(source);
        editor.place(0, 1);
        editor.set_text(&inserted.markdown);
        editor.place(inserted.cursor_line, inserted.cursor_column);
        assert_eq!(
            editor.lines[editor.cy]
                .chars()
                .take(editor.cx)
                .collect::<String>(),
            "[^fn-2]: "
        );
        editor.insert_str("An original footnote.");
        assert!(
            analyze_footnotes(&editor.text())
                .missing_definitions
                .is_empty()
        );
        assert!(editor.undo(), "undo newly typed definition prose");
        assert_eq!(editor.text(), inserted.markdown);
        assert!(
            editor.undo(),
            "undo the entire generated reference and definition"
        );
        assert_eq!(editor.text(), source);
    }

    #[test]
    fn quick_insert_refuses_invalid_carets_and_hidden_markdown_contexts() {
        let source = "λ text `code` %% private %%";
        assert!(
            insert_footnote(source, 1).is_err(),
            "middle of UTF-8 sequence"
        );
        assert!(insert_footnote(source, source.len() + 1).is_err());
        let within_code = source.find("code").unwrap() + 1;
        assert!(insert_footnote(source, within_code).is_err());
        let within_private = source.find("private").unwrap() + 1;
        assert!(insert_footnote(source, within_private).is_err());
        assert!(insert_footnote(&"x".repeat(2 * 1024 * 1024 + 1), 0).is_err());
    }

    #[test]
    fn quick_insert_requires_both_reference_and_definition_to_be_public() {
        for tail in ["```\ncode", "~~~\ncode", "<!-- private", "<pre>\ncode"] {
            let text = format!("Original prose.\n\n{tail}");
            assert!(
                insert_footnote(&text, 8).is_err(),
                "definition was hidden by {tail:?}"
            );
        }
        for text in [
            "",
            "λ first and last",
            "Original.\n\n```\ncode\n```\n",
            "%% private %%\n\nOriginal.",
        ] {
            let offset = if text.starts_with("%%") {
                text.len()
            } else {
                0
            };
            let result = insert_footnote(text, offset).unwrap();
            let parsed = analyze_footnotes(&result.markdown);
            assert_eq!(
                parsed
                    .references
                    .iter()
                    .find(|r| r.label == result.label)
                    .unwrap()
                    .offset,
                offset
            );
            assert_eq!(
                parsed.definitions[&result.label].line_number,
                result.cursor_line + 1
            );
            assert!(result.markdown.ends_with(&format!("[^{}]: ", result.label)));
        }
    }

    #[test]
    fn parses_and_matches_footnotes() {
        let text = "Here is a claim[^1] and another detail[^source].\n\n[^1]: First footnote.\n[^source]: Second footnote.";
        let analysis = analyze_footnotes(text);
        assert_eq!(analysis.references.len(), 2);
        assert_eq!(analysis.definitions.len(), 2);
        assert!(analysis.missing_definitions.is_empty());
        assert!(analysis.unused_definitions.is_empty());
    }

    #[test]
    fn detects_missing_definitions() {
        let text = "A claim with no backing[^missing].";
        let analysis = analyze_footnotes(text);
        assert_eq!(analysis.missing_definitions, vec!["missing"]);
    }

    #[test]
    fn detects_unused_definitions() {
        let text = "Prose without notes.\n\n[^orphan]: I was never linked.";
        let analysis = analyze_footnotes(text);
        assert_eq!(analysis.unused_definitions, vec!["orphan"]);
    }
}

#[cfg(test)]
mod source_span_tests {
    #[test]
    fn reference_spans_retain_original_label_spacing_and_unicode() {
        let text = "λ[^long  label] and [^missing].\n\n[^long label]: Original.\n";
        let result = super::analyze_footnotes(text);
        let spans: Vec<_> = result
            .references
            .iter()
            .map(|r| &text[r.offset..r.end_offset])
            .collect();
        assert_eq!(spans, ["[^long  label]", "[^missing]"]);
    }

    #[test]
    fn lines_are_counted_once_for_all_footnotes() {
        let text: String = (0..1000).map(|i| format!("[^{i}]: A note.\n\n")).collect();
        super::COUNTED.set(0);
        let found = super::analyze_footnotes(&text);
        assert_eq!(found.definitions["0"].line_number, 1);
        assert_eq!(found.definitions["999"].line_number, 1999);
        assert!(super::COUNTED.get() <= text.len());
    }
}
