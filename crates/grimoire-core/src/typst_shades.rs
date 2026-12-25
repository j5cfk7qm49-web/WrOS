//! How Typst source is coloured, and what is wrong with it.

use crate::typst_text::is_closed;
use std::ops::Range;
use typst_syntax::{LinkedNode, SyntaxKind, Tag, highlight};

/// What a stretch of source is, as far as its colour goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shade {
    /// Signs that make something of the words: `*`, `=`, `-`, an escape.
    Mark,
    Strong,
    Emph,
    Heading,
    /// `#align`, `let`, `if`: words that do something.
    Call,
    /// A string, a number, a label.
    Value,
    /// A comment, and source kept as it is.
    Quiet,
}

/// Something Typst can't read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mistake {
    pub at: Range<usize>,
    pub says: String,
}

/// The colours of `source`, in byte ranges. Of two that hold the same letter,
/// the later one is the closer one.
pub fn read(source: &str) -> (Vec<(Range<usize>, Shade)>, Vec<Mistake>) {
    let root = typst_syntax::parse(source);
    let (mut shades, mut mistakes) = (Vec::new(), Vec::new());
    walk(&LinkedNode::new(&root), &mut shades, &mut mistakes);
    (shades, mistakes)
}

fn walk(node: &LinkedNode, shades: &mut Vec<(Range<usize>, Shade)>, mistakes: &mut Vec<Mistake>) {
    if node.kind() == SyntaxKind::Error {
        let (errors, _) = node.get().errors_and_warnings();
        let says = errors
            .first()
            .map_or("Typst can't read this", |e| e.message.as_str())
            .to_string();
        mistakes.push(Mistake {
            at: node.range(),
            says,
        });
        return;
    }
    if node.kind() == SyntaxKind::BlockComment && !is_closed(node.leaf_text()) {
        // Typst takes the rest of the page for a comment and says nothing.
        mistakes.push(Mistake {
            at: node.range(),
            says: "this comment has no end".to_string(),
        });
    }
    let shade = match (node.kind(), highlight(node)) {
        (SyntaxKind::HeadingMarker, _) => Some(Shade::Mark),
        (SyntaxKind::Star | SyntaxKind::Underscore, _) => Some(Shade::Mark),
        (_, None) => None,
        (_, Some(tag)) => match tag {
            Tag::Comment | Tag::Raw => Some(Shade::Quiet),
            Tag::Strong => Some(Shade::Strong),
            Tag::Emph => Some(Shade::Emph),
            Tag::Heading => Some(Shade::Heading),
            Tag::Keyword | Tag::Function | Tag::Interpolated => Some(Shade::Call),
            Tag::Number | Tag::String | Tag::Label | Tag::Ref | Tag::Link => Some(Shade::Value),
            Tag::Error => None,
            _ => Some(Shade::Mark),
        },
    };
    if let Some(shade) = shade {
        shades.push((node.range(), shade));
    }
    for child in node.children() {
        walk(&child, shades, mistakes);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_is_coloured_and_its_mistakes_are_named() {
        let source = "= One\n\n_two_ *three* #align(center)[four]\n\n// five";
        let (shades, mistakes) = read(source);
        assert!(mistakes.is_empty(), "{mistakes:?}");
        let last = |words: &str| {
            let at = source.find(words).unwrap();
            let on = shades.iter().rfind(|(r, _)| r.contains(&at));
            on.map(|(_, shade)| *shade)
        };
        assert_eq!(last("="), Some(Shade::Mark));
        assert_eq!(last("One"), Some(Shade::Heading));
        assert_eq!(last("two"), Some(Shade::Emph));
        assert_eq!(last("three"), Some(Shade::Strong));
        assert_eq!(last("align"), Some(Shade::Call));
        assert_eq!(last("four"), None);
        assert_eq!(last("five"), Some(Shade::Quiet));

        let (_, mistakes) = read("Fine.\n\n#align(center)[four");
        assert_eq!(mistakes.len(), 1, "{mistakes:?}");
        assert!(mistakes[0].at.start >= 7 && !mistakes[0].says.is_empty());

        let (_, mistakes) = read("Fine.\n\n/* a /* b */\n\nHidden.");
        assert_eq!(mistakes.len(), 1, "{mistakes:?}");
        assert!(mistakes[0].says.contains("no end"));
        assert!(read("/* a /* b */ c */ Fine.").1.is_empty());
    }
}
