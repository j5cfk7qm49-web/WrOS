//! Three-way merge of Markdown by paragraph, for a file changed both in WrOS
//! and in Google Drive since they last agreed. A paragraph is a block between
//! blank lines; YAML frontmatter is one block. Changes on one side are taken;
//! the same paragraph changed differently on both sides is a clash for the
//! writer to settle, never a guess.

/// A paragraph changed differently on both sides.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Clash {
    pub mine: String,
    pub theirs: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Piece {
    Same(String),
    Clash(Clash),
}

/// How the writer settles one clash.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Choice {
    Mine,
    Theirs,
    Both,
}

/// Above this many paragraph comparisons the whole file is one clash rather
/// than a slow alignment.
const ALIGN_LIMIT: usize = 4_000_000;

/// The blocks of `text`, without the blank lines between them.
pub fn paragraphs(text: &str) -> Vec<String> {
    let text = text.replace("\r\n", "\n");
    let mut lines = text.lines().peekable();
    let mut blocks = Vec::new();
    // Frontmatter stays one block even when it holds blank lines.
    if lines.peek() == Some(&"---") {
        let mut front = vec![lines.next().unwrap_or_default()];
        for line in lines.by_ref() {
            front.push(line);
            if line == "---" {
                break;
            }
        }
        blocks.push(front.join("\n"));
    }
    let mut current: Vec<&str> = Vec::new();
    for line in lines {
        if line.trim().is_empty() {
            if !current.is_empty() {
                blocks.push(current.join("\n"));
                current.clear();
            }
        } else {
            current.push(line);
        }
    }
    if !current.is_empty() {
        blocks.push(current.join("\n"));
    }
    blocks
}

/// For each paragraph of `a`, the index it matches in `b` on a longest common subsequence.
fn align(a: &[String], b: &[String]) -> Vec<Option<usize>> {
    let (n, m) = (a.len(), b.len());
    let mut lengths = vec![vec![0u32; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            lengths[i][j] = if a[i] == b[j] {
                lengths[i + 1][j + 1] + 1
            } else {
                lengths[i + 1][j].max(lengths[i][j + 1])
            };
        }
    }
    let mut matched = vec![None; n];
    let (mut i, mut j) = (0, 0);
    while i < n && j < m {
        if a[i] == b[j] {
            matched[i] = Some(j);
            i += 1;
            j += 1;
        } else if lengths[i + 1][j] >= lengths[i][j + 1] {
            i += 1;
        } else {
            j += 1;
        }
    }
    matched
}

fn split_eol(line: &str) -> (&str, &str) {
    if let Some(body) = line.strip_suffix("\r\n") {
        (body, "\r\n")
    } else if let Some(body) = line.strip_suffix('\n') {
        (body, "\n")
    } else {
        (line, "")
    }
}

fn opening_fence(body: &str) -> Option<(char, usize)> {
    let trimmed = body.trim_start_matches(' ');
    if body.len() - trimmed.len() > 3 {
        return None;
    }
    let ch = trimmed.chars().next()?;
    if ch != '`' && ch != '~' {
        return None;
    }
    let len = trimmed.chars().take_while(|&c| c == ch).count();
    if len < 3 {
        return None;
    }
    if ch == '`' && trimmed[len..].contains('`') {
        return None;
    }
    Some((ch, len))
}

fn closes_fence(body: &str, (ch, min_len): (char, usize)) -> bool {
    let trimmed = body.trim_start_matches(' ');
    if body.len() - trimmed.len() > 3 {
        return false;
    }
    let len = trimmed.chars().take_while(|&c| c == ch).count();
    len >= min_len && trimmed[len..].trim().is_empty()
}

/// Split `text` into alternating content blocks and separator runs so that
/// `segments(text).concat() == text` for every input (LF, CRLF, blank-only,
/// EOF without newline, YAML frontmatter, and fenced code blocks).
fn segments(text: &str) -> Vec<String> {
    if text.is_empty() {
        return Vec::new();
    }
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    let mut out = Vec::new();
    let mut i = 0;

    // Frontmatter stays one content block even when it holds blank lines.
    let mut pending_eol = String::new();
    if let Some(&first) = lines.first() {
        let (first_body, first_eol) = split_eol(first);
        if first_body == "---"
            && let Some(close) = lines[1..].iter().position(|l| split_eol(l).0 == "---")
        {
            let end = close + 1;
            let mut front = String::from(first_body);
            front.push_str(first_eol);
            for &line in &lines[1..end] {
                front.push_str(line);
            }
            let (close_body, close_eol) = split_eol(lines[end]);
            front.push_str(close_body);
            out.push(front);
            pending_eol.push_str(close_eol);
            i = end + 1;
        }
    }

    let mut content = String::new();
    let mut sep = String::new();
    let mut fence: Option<(char, usize)> = None;

    while i < lines.len() {
        let raw = lines[i];
        let (body, eol) = split_eol(raw);
        let blank = body.trim().is_empty();

        if let Some(f) = fence {
            content.push_str(&pending_eol);
            pending_eol.clear();
            content.push_str(body);
            pending_eol.push_str(eol);
            if closes_fence(body, f) {
                fence = None;
            }
        } else if blank {
            if !content.is_empty() {
                out.push(std::mem::take(&mut content));
            }
            if !pending_eol.is_empty() {
                sep.push_str(&pending_eol);
                pending_eol.clear();
            }
            sep.push_str(raw);
        } else {
            if !sep.is_empty() {
                out.push(std::mem::take(&mut sep));
            } else if content.is_empty() && !pending_eol.is_empty() {
                out.push(std::mem::take(&mut pending_eol));
            }
            if !content.is_empty() {
                content.push_str(&pending_eol);
                pending_eol.clear();
            }
            content.push_str(body);
            pending_eol.push_str(eol);
            fence = opening_fence(body);
        }
        i += 1;
    }

    if !content.is_empty() {
        out.push(content);
    }
    if !pending_eol.is_empty() {
        sep.push_str(&pending_eol);
    }
    if !sep.is_empty() {
        out.push(sep);
    }
    out
}

/// Each side split into its body and its trailing line-ending-only segment:
/// (base body, base EOL, mine body, mine EOL, theirs body, theirs EOL).
type EolSplit<'a> = (
    &'a [String],
    &'a [String],
    &'a [String],
    &'a [String],
    &'a [String],
    &'a [String],
);

fn split_trailing_eol<'a>(
    base: &'a [String],
    mine: &'a [String],
    theirs: &'a [String],
) -> Option<EolSplit<'a>> {
    let split = |side: &'a [String]| -> (&'a [String], &'a [String]) {
        if let Some(last) = side.last()
            && !last.is_empty()
            && last.bytes().all(|b| b == b'\r' || b == b'\n')
        {
            (&side[..side.len() - 1], &side[side.len() - 1..])
        } else {
            (side, &[])
        }
    };
    let (b_head, b_tail) = split(base);
    let (m_head, m_tail) = split(mine);
    let (t_head, t_tail) = split(theirs);
    let any_tail = !b_tail.is_empty() || !m_tail.is_empty() || !t_tail.is_empty();
    let any_head_missing = b_head.is_empty() || m_head.is_empty() || t_head.is_empty();
    (any_tail && !any_head_missing).then_some((b_head, b_tail, m_head, m_tail, t_head, t_tail))
}

/// Settle one stretch between segments all three versions share.
fn resolve(
    base: &[String],
    mine: &[String],
    theirs: &[String],
    pieces: &mut Vec<Piece>,
    at_end: bool,
) {
    let take = |side: &[String], pieces: &mut Vec<Piece>| {
        pieces.extend(side.iter().cloned().map(Piece::Same));
    };
    if mine == base {
        take(theirs, pieces);
    } else if theirs == base || mine == theirs {
        take(mine, pieces);
    } else if base.len() > 1 && mine.len() == base.len() && theirs.len() == base.len() {
        // Neighbouring edits, segment for segment: ask only where both changed.
        for i in 0..base.len() {
            resolve(
                &base[i..=i],
                &mine[i..=i],
                &theirs[i..=i],
                pieces,
                at_end && i + 1 == base.len(),
            );
        }
    } else if at_end
        && let Some((b_head, b_tail, m_head, m_tail, t_head, t_tail)) =
            split_trailing_eol(base, mine, theirs)
    {
        // Merge an optional EOF newline independently of the final paragraph.
        resolve(b_head, m_head, t_head, pieces, false);
        resolve(b_tail, m_tail, t_tail, pieces, true);
    } else {
        pieces.push(Piece::Clash(Clash {
            mine: mine.concat(),
            theirs: theirs.concat(),
        }));
    }
}

/// Paragraph and separator pieces of the merge of `mine` and `theirs` against their common `base`.
pub fn three_way(base: &str, mine: &str, theirs: &str) -> Vec<Piece> {
    let (base, mine, theirs) = (segments(base), segments(mine), segments(theirs));
    let mut pieces = Vec::new();
    let too_big = base.len().saturating_mul(mine.len().max(theirs.len())) > ALIGN_LIMIT;
    if too_big {
        resolve(&base, &mine, &theirs, &mut pieces, true);
        return pieces;
    }
    let (in_mine, in_theirs) = (align(&base, &mine), align(&base, &theirs));
    let (mut b, mut m, mut t) = (0, 0, 0);
    for anchor in 0..=base.len() {
        // An anchor is a base segment both sides kept, in order; the end is one too.
        let at = if anchor == base.len() {
            Some((mine.len(), theirs.len()))
        } else {
            match (in_mine[anchor], in_theirs[anchor]) {
                (Some(x), Some(y)) if x >= m && y >= t => Some((x, y)),
                _ => None,
            }
        };
        let Some((x, y)) = at else { continue };
        resolve(
            &base[b..anchor],
            &mine[m..x],
            &theirs[t..y],
            &mut pieces,
            anchor == base.len(),
        );
        if anchor < base.len() {
            pieces.push(Piece::Same(base[anchor].clone()));
        }
        (b, m, t) = (anchor + 1, x + 1, y + 1);
    }
    pieces
}

fn uses_crlf(pieces: &[Piece]) -> bool {
    pieces.iter().any(|p| match p {
        Piece::Same(s) => s.contains("\r\n"),
        Piece::Clash(c) => c.mine.contains("\r\n") || c.theirs.contains("\r\n"),
    })
}

/// The merged text, one choice per clash in order, preserving exact separators.
pub fn assemble(pieces: &[Piece], choices: &[Choice]) -> String {
    let mut choices = choices.iter();
    let eol = if uses_crlf(pieces) { "\r\n" } else { "\n" };
    let blank = if eol == "\r\n" { "\r\n\r\n" } else { "\n\n" };
    let mut out = String::new();
    for piece in pieces {
        match piece {
            Piece::Same(text) => out.push_str(text),
            Piece::Clash(clash) => match choices.next().copied().unwrap_or(Choice::Both) {
                Choice::Mine => out.push_str(&clash.mine),
                Choice::Theirs => out.push_str(&clash.theirs),
                Choice::Both => {
                    if clash.mine.is_empty() {
                        out.push_str(&clash.theirs);
                    } else if clash.theirs.is_empty() {
                        out.push_str(&clash.mine);
                    } else {
                        out.push_str(&clash.mine);
                        if !clash.mine.ends_with(blank) && !clash.theirs.starts_with(blank) {
                            if clash.mine.ends_with(eol) || clash.theirs.starts_with(eol) {
                                out.push_str(eol);
                            } else {
                                out.push_str(blank);
                            }
                        }
                        out.push_str(&clash.theirs);
                    }
                }
            },
        }
    }
    out
}

/// How many clashes `pieces` holds.
pub fn clashes(pieces: &[Piece]) -> usize {
    pieces
        .iter()
        .filter(|p| matches!(p, Piece::Clash(_)))
        .count()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn merged(base: &str, mine: &str, theirs: &str) -> (String, usize) {
        let pieces = three_way(base, mine, theirs);
        (
            assemble(&pieces, &vec![Choice::Mine; clashes(&pieces)]),
            clashes(&pieces),
        )
    }

    #[test]
    fn edits_to_different_paragraphs_combine_without_asking() {
        let base = "A\n\nB\n\nC\n";
        assert_eq!(
            merged(base, "A1\n\nB\n\nC\n", "A\n\nB\n\nC2\n"),
            ("A1\n\nB\n\nC2\n".into(), 0)
        );
        // Insertions in different places, one on each side.
        assert_eq!(
            merged(
                base,
                "A\n\nNew mine\n\nB\n\nC\n",
                "A\n\nB\n\nC\n\nNew theirs\n"
            ),
            ("A\n\nNew mine\n\nB\n\nC\n\nNew theirs\n".into(), 0)
        );
    }

    #[test]
    fn the_same_paragraph_changed_differently_is_a_clash_with_both_texts() {
        let pieces = three_way(
            "A\n\nB\n\nC\n",
            "A\n\nB mine\n\nC\n",
            "A\n\nB theirs\n\nC\n",
        );
        assert_eq!(clashes(&pieces), 1);
        assert!(pieces.contains(&Piece::Clash(Clash {
            mine: "B mine".into(),
            theirs: "B theirs".into()
        })));
        assert_eq!(assemble(&pieces, &[Choice::Theirs]), "A\n\nB theirs\n\nC\n");
        assert_eq!(
            assemble(&pieces, &[Choice::Both]),
            "A\n\nB mine\n\nB theirs\n\nC\n"
        );
        assert_eq!(assemble(&pieces, &[Choice::Mine]), "A\n\nB mine\n\nC\n");
    }

    #[test]
    fn neighbouring_edits_ask_only_about_the_paragraph_both_changed() {
        let pieces = three_way(
            "A\n\nB\n\nC\n",
            "A mine\n\nB\n\nC\n",
            "A theirs\n\nB theirs\n\nC\n",
        );
        assert_eq!(clashes(&pieces), 1);
        assert_eq!(
            assemble(&pieces, &[Choice::Mine]),
            "A mine\n\nB theirs\n\nC\n"
        );
    }

    #[test]
    fn identical_edits_and_one_sided_deletions_need_no_choice() {
        assert_eq!(
            merged("A\n\nB\n", "A\n\nB2\n", "A\n\nB2\n"),
            ("A\n\nB2\n".into(), 0)
        );
        assert_eq!(
            merged("A\n\nB\n\nC\n", "A\n\nC\n", "A\n\nB\n\nC\n"),
            ("A\n\nC\n".into(), 0)
        );
    }

    #[test]
    fn frontmatter_is_one_block_and_blank_line_runs_separate_paragraphs() {
        assert_eq!(
            paragraphs(
                "---\ntitle: X\n\nstatus: draft\n---\n\nBody one\nline two\n\n\n\nBody two\n"
            ),
            vec![
                "---\ntitle: X\n\nstatus: draft\n---",
                "Body one\nline two",
                "Body two"
            ]
        );
        assert!(paragraphs("").is_empty());
    }

    #[test]
    fn merge_keeps_stanza_spacing() {
        // Poem: local edits stanza A, Drive adds a deliberate extra blank line before B.
        let base = "Stanza A\n\nStanza B\n";
        let mine = "Stanza A revised\n\nStanza B\n";
        let theirs = "Stanza A\n\n\nStanza B\n";
        let pieces = three_way(base, mine, theirs);
        if clashes(&pieces) == 0 {
            assert_eq!(
                assemble(&pieces, &[]),
                "Stanza A revised\n\n\nStanza B\n",
                "both local text and extra blank line must survive"
            );
        } else {
            assert!(
                assemble(&pieces, &vec![Choice::Theirs; clashes(&pieces)])
                    .contains("\n\n\nStanza B"),
                "clash must keep Drive spacing intact"
            );
        }

        // Fenced text with an added blank line inside the fence.
        let f_base = "Intro\n\n```\nline one\n\nline two\n```\n\nOutro\n";
        let f_mine = "Intro local\n\n```\nline one\n\nline two\n```\n\nOutro\n";
        let f_theirs = "Intro\n\n```\nline one\n\n\nline two\n```\n\nOutro\n";
        let f_pieces = three_way(f_base, f_mine, f_theirs);
        assert_eq!(clashes(&f_pieces), 0);
        assert_eq!(
            assemble(&f_pieces, &[]),
            "Intro local\n\n```\nline one\n\n\nline two\n```\n\nOutro\n"
        );

        // Blank-only input stays blank-only.
        let b_pieces = three_way("\n\n", "\n\n", "\n\n\n");
        assert_eq!(clashes(&b_pieces), 0);
        assert_eq!(assemble(&b_pieces, &[]), "\n\n\n");

        // CRLF line endings survive without synthesizing LF.
        let c_base = "Alpha\r\n\r\nBeta\r\n";
        let c_mine = "Alpha local\r\n\r\nBeta\r\n";
        let c_theirs = "Alpha\r\n\r\n\r\nBeta\r\n";
        let c_pieces = three_way(c_base, c_mine, c_theirs);
        assert_eq!(clashes(&c_pieces), 0);
        assert_eq!(assemble(&c_pieces, &[]), "Alpha local\r\n\r\n\r\nBeta\r\n");

        // No trailing newline at EOF is preserved.
        let e_pieces = three_way("A\n\nB", "A1\n\nB", "A\n\nB2");
        assert_eq!(clashes(&e_pieces), 0);
        assert_eq!(assemble(&e_pieces, &[]), "A1\n\nB2");

        // YAML front matter with internal blank line and surrounding spacing survives.
        let y_base = "---\ntitle: Poem\n\ndraft: true\n---\n\nLine 1\n";
        let y_mine = "---\ntitle: Poem\n\ndraft: false\n---\n\nLine 1\n";
        let y_theirs = "---\ntitle: Poem\n\ndraft: true\n---\n\n\nLine 1\n";
        let y_pieces = three_way(y_base, y_mine, y_theirs);
        assert_eq!(clashes(&y_pieces), 0);
        assert_eq!(
            assemble(&y_pieces, &[]),
            "---\ntitle: Poem\n\ndraft: false\n---\n\n\nLine 1\n"
        );

        // Clashing spacing edits ask explicitly and preserve Both/Mine/Theirs.
        let s_pieces = three_way("A\n\nB\n", "A\n\n\nB\n", "A\n\n\n\nB\n");
        assert_eq!(clashes(&s_pieces), 1);
        assert_eq!(assemble(&s_pieces, &[Choice::Mine]), "A\n\n\nB\n");
        assert_eq!(assemble(&s_pieces, &[Choice::Theirs]), "A\n\n\n\nB\n");

        // Choice::Both on CRLF clash uses CRLF separator.
        let cb_pieces = three_way(
            "A\r\n\r\nB\r\n",
            "A\r\n\r\nB mine\r\n",
            "A\r\n\r\nB theirs\r\n",
        );
        assert_eq!(clashes(&cb_pieces), 1);
        assert_eq!(
            assemble(&cb_pieces, &[Choice::Both]),
            "A\r\n\r\nB mine\r\n\r\nB theirs\r\n"
        );
    }

    #[test]
    fn cr264_4972265693_merges_eof_newline_independently_of_last_paragraph() {
        let pieces = three_way("A", "A.", "A\n");
        assert_eq!(clashes(&pieces), 0);
        assert_eq!(assemble(&pieces, &[]), "A.\n");
    }

    #[test]
    fn cr264_4974106375_keeps_paragraph_separator_when_taking_drive_edit() {
        // Interior stretch before shared "P2" with differing segment lengths:
        // mine adds a paragraph keeping "\n\n", theirs replaces the separator
        // with "\n" (or drops it). Taking Mine must keep "\n\n" before P2.
        let pieces = three_way("P1\n\nP2", "P1 mine\n\nExtra\n\nP2", "P1 theirs\nP2");
        assert_eq!(clashes(&pieces), 1);
        assert_eq!(assemble(&pieces, &[Choice::Mine]), "P1 mine\n\nExtra\n\nP2");
        assert_eq!(assemble(&pieces, &[Choice::Theirs]), "P1 theirs\nP2");
    }
}

#[test]
fn cr264_4976658556_keeps_final_newline_when_one_side_deletes_paragraph() {
    let pieces = three_way("A\n\nB\n", "A\n\n", "A\n\nB edited\n");
    assert_eq!(
        pieces,
        vec![
            Piece::Same("A".into()),
            Piece::Same("\n\n".into()),
            Piece::Clash(Clash {
                mine: String::new(),
                theirs: "B edited\n".into(),
            }),
        ]
    );
    // Independent EOF newline edit still merges cleanly when all heads exist.
    let eol_pieces = three_way("A", "A.", "A\n");
    assert_eq!(
        eol_pieces,
        vec![Piece::Same("A.".into()), Piece::Same("\n".into())]
    );
}
