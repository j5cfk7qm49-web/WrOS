//! CommonMark fenced code block detection backed by `pulldown-cmark`.

use pulldown_cmark::{CodeBlockKind, Event, Options, Parser, Tag, TagEnd};

/// The closing fence to append so `body` does not end inside an open fenced
/// code block, or `None` when it doesn't. CommonMark rules via `pulldown-cmark`.
///
/// Only a fence outside any block quote or list item counts: one inside a
/// container closes with the container, and a fence appended at the left
/// margin would instead open a new block that swallows what follows.
pub(crate) fn unclosed_fence(body: &str) -> Option<String> {
    let normalized = trailing_tabs_as_spaces(body);
    let body = normalized.as_str();
    let mut last_unclosed: Option<String> = None;
    let mut containers = 0usize;
    for (event, range) in Parser::new_ext(body, Options::empty()).into_offset_iter() {
        match event {
            Event::Start(Tag::BlockQuote(_) | Tag::Item) => containers += 1,
            Event::End(TagEnd::BlockQuote(_) | TagEnd::Item) => {
                containers = containers.saturating_sub(1);
            }
            _ => {}
        }
        if containers > 0 {
            continue;
        }
        if let Event::Start(Tag::CodeBlock(CodeBlockKind::Fenced(_))) = event {
            if range.end != body.len() {
                continue;
            }
            let slice = &body[range.start..range.end];
            let Some((fence_ch, fence_len)) = opening_fence(slice) else {
                continue;
            };
            let trimmed_end = slice.trim_end_matches(['\n', '\r']);
            let last_line = trimmed_end
                .rsplit('\n')
                .next()
                .unwrap_or(trimmed_end)
                .trim_end_matches('\r');
            let is_single_line = !trimmed_end.contains('\n');
            if is_single_line || !is_closing_fence(last_line, fence_ch, fence_len) {
                last_unclosed = Some(std::iter::repeat_n(fence_ch as char, fence_len).collect());
            }
        }
    }
    last_unclosed
}

/// The text that ends an HTML block still open at the end of `body`, for the
/// block kinds that only end at their own marker (a comment, `<pre>`,
/// `<script>`, `<style>`, `<textarea>`, `<?`, `<!X` and CDATA). Without it,
/// whatever is written after `body` lands inside the block. Blocks that end at
/// a blank line need nothing, and neither do blocks in a quote or list item.
pub(crate) fn unclosed_html(body: &str) -> Option<String> {
    let normalized = trailing_tabs_as_spaces(body);
    let body = normalized.as_str();
    let mut containers = 0usize;
    let mut open = None;
    for (event, range) in Parser::new_ext(body, Options::empty()).into_offset_iter() {
        match event {
            Event::Start(Tag::BlockQuote(_) | Tag::Item) => containers += 1,
            Event::End(TagEnd::BlockQuote(_) | TagEnd::Item) => {
                containers = containers.saturating_sub(1);
            }
            Event::Start(Tag::HtmlBlock) if containers == 0 => {
                open = (range.end == body.len())
                    .then(|| html_block_end(&body[range.start..range.end]))
                    .flatten();
            }
            _ => {}
        }
    }
    open
}

fn html_block_end(block: &str) -> Option<String> {
    let start = block.trim_start_matches(' ');
    let lower = start.to_ascii_lowercase();
    // The end may overlap the opening (`<!-->`, `<!--->`, `<?>`), so look in
    // the whole block. No opening below contains its own end.
    let marker = |end: &str| (!lower.contains(end)).then(|| end.to_owned());
    if lower.starts_with("<!--") {
        return marker("-->");
    }
    if lower.starts_with("<?") {
        return marker("?>");
    }
    if lower.starts_with("<![cdata[") {
        return marker("]]>");
    }
    if lower.starts_with("<!") && lower.as_bytes().get(2).is_some_and(u8::is_ascii_alphabetic) {
        return marker(">");
    }
    for tag in ["pre", "script", "style", "textarea"] {
        let open = format!("<{tag}");
        let follows = lower.as_bytes().get(open.len());
        if lower.starts_with(&open)
            && follows.is_none_or(|b| matches!(b, b'>' | b' ' | b'\t' | b'\n' | b'\r'))
        {
            return marker(&format!("</{tag}>"));
        }
    }
    None
}

/// `body` with tabs that end a line turned into spaces, byte for byte, so a
/// closing fence followed by a tab is still read as closing.
fn trailing_tabs_as_spaces(body: &str) -> String {
    let mut out = String::with_capacity(body.len());
    for line in body.split_inclusive('\n') {
        let (text, end) = match line.strip_suffix('\n') {
            Some(text) => match text.strip_suffix('\r') {
                Some(text) => (text, "\r\n"),
                None => (text, "\n"),
            },
            None => (line, ""),
        };
        let kept = text.trim_end_matches([' ', '\t']);
        out.push_str(kept);
        out.push_str(&" ".repeat(text.len() - kept.len()));
        out.push_str(end);
    }
    out
}

fn opening_fence(slice: &str) -> Option<(u8, usize)> {
    let first_line = slice
        .split('\n')
        .next()
        .unwrap_or(slice)
        .trim_end_matches('\r');
    let leading = first_line.bytes().take_while(|&b| b == b' ').count();
    if leading > 3 {
        return None;
    }
    let rest = &first_line[leading..];
    let ch = *rest.as_bytes().first()?;
    if ch != b'`' && ch != b'~' {
        return None;
    }
    let len = rest.bytes().take_while(|&b| b == ch).count();
    (len >= 3).then_some((ch, len))
}

fn is_closing_fence(line: &str, ch: u8, min_len: usize) -> bool {
    let leading = line.bytes().take_while(|&b| b == b' ').count();
    if leading > 3 {
        return false;
    }
    let rest = &line[leading..];
    let count = rest.bytes().take_while(|&b| b == ch).count();
    if count < min_len {
        return false;
    }
    rest[count..].bytes().all(|b| matches!(b, b' ' | b'\t'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn closed_and_plain_bodies_return_none() {
        assert_eq!(unclosed_fence(""), None);
        assert_eq!(unclosed_fence("Plain text."), None);
        assert_eq!(unclosed_fence("```rust\nlet x = 1;\n```"), None);
        assert_eq!(unclosed_fence("```rust\nlet x = 1;\n```\n"), None);
        assert_eq!(unclosed_fence("~~~~\ncode\n~~~~~\n"), None);
    }

    #[test]
    fn unclosed_fences_return_matching_closing_fence() {
        assert_eq!(
            unclosed_fence("```rust\nlet x = 1;").as_deref(),
            Some("```")
        );
        assert_eq!(unclosed_fence("````\n```\nnested").as_deref(), Some("````"));
        assert_eq!(unclosed_fence("~~~~\ntilde").as_deref(), Some("~~~~"));
        assert_eq!(unclosed_fence("```").as_deref(), Some("```"));
    }

    #[test]
    fn cr265_html_pre_and_div_blocks_ignore_literal_fence() {
        assert_eq!(unclosed_fence("<pre>\n```\n</pre>\n"), None);
        assert_eq!(unclosed_fence("<div>\n```\n</div>\n"), None);
    }

    #[test]
    fn cr265_4977214282_autolink_does_not_suppress_fence_repair() {
        assert_eq!(
            unclosed_fence("```\na\n```\n<https://example.com>\n```\nb").as_deref(),
            Some("```")
        );
        assert_eq!(
            unclosed_fence("```\na\n```\n<user@example.com>\n```\nb").as_deref(),
            Some("```")
        );
    }

    #[test]
    fn cr265_4977214289_inline_html_in_paragraph_does_not_suppress_fence_repair() {
        assert_eq!(
            unclosed_fence("```\na\n```\n\nParagraph\n<span>\n```\nb").as_deref(),
            Some("```")
        );
    }

    #[test]
    fn cr265_4978737507_heading_ends_paragraph_before_type7_html_block() {
        assert_eq!(
            unclosed_fence("```\na\n```\n\n# Heading\n<span>\n```\n").as_deref(),
            None
        );
    }

    #[test]
    fn cr265_4978737521_slash_valued_attribute_starts_html_block() {
        assert_eq!(
            unclosed_fence("```\na\n```\n\n<a href=/>\n```\n").as_deref(),
            None
        );
    }

    #[test]
    fn cr264_4979578289_malformed_tag_does_not_suppress_fence_repair() {
        assert_eq!(
            unclosed_fence("<x a=\"b\"c>\n```\ncode").as_deref(),
            Some("```")
        );
    }

    #[test]
    fn cr264_4985703612_a_tab_after_a_closing_fence_still_closes_it() {
        assert_eq!(
            unclosed_fence("```\na\n```\t\n~~~\nb\n").as_deref(),
            Some("~~~")
        );
        assert_eq!(unclosed_fence("```\na\n```\t\n"), None);
    }

    #[test]
    fn cr264_4985703624_an_unfinished_html_block_gets_its_end_marker() {
        assert_eq!(
            unclosed_html("Root\n\n<!--\nhidden").as_deref(),
            Some("-->")
        );
        assert_eq!(unclosed_html("Root\n<!--").as_deref(), Some("-->"));
        assert_eq!(unclosed_html("<!-- done -->\n"), None);
        assert_eq!(unclosed_html("<pre>\ncode").as_deref(), Some("</pre>"));
        assert_eq!(unclosed_html("<pre>\ncode\n</pre>\n"), None);
        assert_eq!(unclosed_html("<div>\nblock"), None);
        assert_eq!(unclosed_html("> <!--\n> quoted"), None);
        assert_eq!(unclosed_html("Plain text."), None);
    }

    #[test]
    fn cr264_4985956282_a_tab_after_a_closing_fence_still_lets_html_count() {
        assert_eq!(
            unclosed_html("```\na\n```\t\n<!--\nhidden").as_deref(),
            Some("-->")
        );
    }

    #[test]
    fn cr264_4985956286_a_block_whose_end_overlaps_its_opening_is_closed() {
        assert_eq!(unclosed_html("<!-->\n"), None);
        assert_eq!(unclosed_html("<!--->\n"), None);
        assert_eq!(unclosed_html("<?>\n"), None);
        assert_eq!(unclosed_html("Root\n\n<?php\nx").as_deref(), Some("?>"));
    }

    #[test]
    fn a_fence_inside_a_block_quote_or_list_item_is_left_to_its_container() {
        assert_eq!(unclosed_fence("> ```\n> a\n"), None);
        assert_eq!(unclosed_fence("- ```\n  a\n"), None);
        assert_eq!(unclosed_fence("```\na\n```\n\n> ```\n> b\n"), None);
        assert_eq!(
            unclosed_fence("> quoted\n\n```\ncode").as_deref(),
            Some("```")
        );
    }

    #[test]
    fn cr264_4979578309_inline_span_after_paragraph_does_not_suppress_fence_repair() {
        assert_eq!(
            unclosed_fence("Paragraph\n<span>\n```\ncode").as_deref(),
            Some("```")
        );
    }
}
