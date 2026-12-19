//! CommonMark fenced code block detection backed by `pulldown-cmark`.

use pulldown_cmark::{CodeBlockKind, Event, Options, Parser, Tag, TagEnd};

/// The closing fence to append so `body` does not end inside an open fenced
/// code block, or `None` when it doesn't. CommonMark rules via `pulldown-cmark`.
///
/// Only a fence outside any block quote or list item counts: one inside a
/// container closes with the container, and a fence appended at the left
/// margin would instead open a new block that swallows what follows.
pub(crate) fn unclosed_fence(body: &str) -> Option<String> {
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
