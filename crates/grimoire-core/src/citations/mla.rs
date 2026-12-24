//! The pinned MLA 9 citation style, shared by the Word and PDF renderers.

use anyhow::{Context, Result, ensure};
use hayagriva::citationberg::{IndependentStyle, LocaleFile, json::Item, taxonomy::Locator};
use hayagriva::{
    BibliographyDriver, BibliographyRequest, CitationItem, CitationRequest, ElemChild, ElemMeta,
    Formatted, Formatting, LocatorPayload, SpecificLocator,
};
use std::collections::BTreeMap;

use super::{Cite, CiteLocator};
use crate::sources::{Record, Sources};

const STYLE: &str = include_str!("../../../../assets/csl/modern-language-association.csl");
const LOCALE: &str = include_str!("../../../../assets/csl/locales-en-US.xml");

#[derive(Debug)]
pub struct PaperCitations {
    pub citations: Vec<Vec<Formatted>>,
    pub works_cited: Vec<Vec<Formatted>>,
}

pub fn works_cited_line(record: &Record) -> Result<String> {
    let key = "preview";
    let mut record = record.clone();
    record.insert("id".into(), serde_json::Value::String(key.into()));
    let mut sources = Sources::default();
    sources.add(record)?;
    let rendered = render(
        &sources,
        &[vec![Cite {
            key,
            page: None,
            locator: None,
            suppress_author: false,
        }]],
    )?;
    let entry = rendered
        .works_cited
        .first()
        .context("The MLA processor returned no Works Cited entry.")?;
    Ok(entry.iter().map(|run| run.text.as_str()).collect())
}

pub fn render(sources: &Sources, groups: &[Vec<Cite<'_>>]) -> Result<PaperCitations> {
    let style = IndependentStyle::from_xml(STYLE).context("Reading the bundled MLA 9 style")?;
    let locales = [LocaleFile::from_xml(LOCALE)
        .context("Reading the bundled MLA locale")?
        .into()];

    let mut records = BTreeMap::new();
    for cite in groups.iter().flatten() {
        if records.contains_key(cite.key) {
            continue;
        }
        let mut data = sources
            .get(cite.key)
            .with_context(|| format!("No project source uses the key {}.", cite.key))?
            .clone();
        // WrOS's own bookkeeping isn't citation data, and the CSL reader rejects object
        // values: `_wros`, and `x-` fields such as `x-wros-library` and `x-wros-catalogue`.
        data.retain(|field, _| field != "_wros" && !field.starts_with("x-"));
        let item: Item = serde_json::from_value(serde_json::Value::Object(data))
            .with_context(|| format!("Check the details for source {}.", cite.key))?;
        records.insert(cite.key, item);
    }

    let mut driver = BibliographyDriver::new();
    for group in groups {
        driver.citation(CitationRequest::from_items(
            group
                .iter()
                .map(|cite| {
                    let specific = match &cite.locator {
                        Some(CiteLocator::Chapter(ch)) => Some(SpecificLocator(
                            Locator::Chapter,
                            LocatorPayload::Str(ch.as_str()),
                        )),
                        Some(CiteLocator::Page(page)) => Some(SpecificLocator(
                            Locator::Page,
                            LocatorPayload::Str(page.as_str()),
                        )),
                        None => cite
                            .page
                            .map(|page| SpecificLocator(Locator::Page, LocatorPayload::Str(page))),
                    };
                    CitationItem::with_locator(&records[cite.key], specific)
                })
                .collect(),
            &style,
            &locales,
        ));
    }
    let rendered = driver.finish(BibliographyRequest::new(&style, None, &locales));
    ensure!(
        rendered.citations.len() == groups.len(),
        "The MLA processor returned an incomplete citation list."
    );
    let citations = rendered
        .citations
        .into_iter()
        .zip(groups)
        .map(|(cite, group)| {
            if group.iter().any(|c| c.suppress_author) {
                suppress_names(&cite.citation.0, group, sources)
            } else {
                let mut out = Vec::new();
                flatten(&cite.citation.0, false, &mut out)?;
                Ok(out)
            }
        })
        .collect::<Result<Vec<_>>>()?;
    let mut works_cited = Vec::new();
    if let Some(bibliography) = rendered.bibliography {
        for entry in bibliography.items {
            let mut runs = Vec::new();
            flatten(&entry.content.0, false, &mut runs)?;
            works_cited.push(runs);
        }
    }
    Ok(PaperCitations {
        citations,
        works_cited,
    })
}

/// A source without an author, but with an editor say, as it is cited without that name: by its
/// title. `None` for any other source.
fn by_title(cite: &Cite<'_>, sources: &Sources) -> Result<Option<Vec<Formatted>>> {
    let named = |value: &serde_json::Value| {
        value.as_array().is_some_and(|people| {
            people
                .iter()
                .any(|p| p.get("family").is_some() || p.get("literal").is_some())
        })
    };
    let Some(record) = sources.get(cite.key) else {
        return Ok(None);
    };
    if record.get("author").is_some_and(named)
        || record.get("title").is_none()
        || !record.values().any(named)
    {
        return Ok(None);
    }
    let mut record = record.clone();
    record.retain(|_, value| !named(value));
    let mut alone = Sources::default();
    alone.add(record)?;
    let cite = Cite {
        key: cite.key,
        page: cite.page,
        locator: cite.locator.clone(),
        suppress_author: false,
    };
    let mut runs = render(&alone, &[vec![cite]])?
        .citations
        .pop()
        .unwrap_or_default();
    if let Some(run) = runs.first_mut() {
        run.text = run.text.trim_start_matches('(').to_owned();
    }
    if let Some(run) = runs.last_mut() {
        run.text = run.text.trim_end_matches(')').to_owned();
    }
    runs.retain(|run| !run.text.is_empty());
    Ok(Some(runs))
}

fn suppress_names(
    children: &[ElemChild],
    group: &[Cite<'_>],
    sources: &Sources,
) -> Result<Vec<Formatted>> {
    // The MLA layout wraps each source in an Entry node. Keep the locator and
    // disambiguating title from the regular citation, and remove only names.
    let entries: Vec<_> = children
        .iter()
        .filter_map(|child| match child {
            ElemChild::Elem(elem) => match elem.meta {
                Some(ElemMeta::Entry(i)) => Some((i, &elem.children.0)),
                _ => None,
            },
            _ => None,
        })
        .collect();
    ensure!(
        entries.len() == group.len(),
        "The MLA processor could not distinguish the sources in this citation."
    );
    let mut out = Vec::new();
    for (i, children) in entries {
        let cite = group
            .get(i)
            .context("The MLA processor returned an unknown source")?;
        let mut entry = Vec::new();
        match cite
            .suppress_author
            .then(|| by_title(cite, sources))
            .transpose()?
            .flatten()
        {
            Some(titled) => entry = titled,
            None => flatten(children, cite.suppress_author, &mut entry)?,
        }
        while entry.first().is_some_and(|t| t.text.trim().is_empty()) {
            entry.remove(0);
        }
        if let Some(first) = entry.first_mut() {
            first.text = first.text.trim_start().to_owned();
        }
        if entry.is_empty() {
            continue;
        }
        out.push(plain(if out.is_empty() { "(" } else { "; " }));
        out.extend(entry);
    }
    if !out.is_empty() {
        out.push(plain(")"));
    }
    Ok(out)
}

fn plain(text: &str) -> Formatted {
    Formatted {
        text: text.to_owned(),
        formatting: Formatting::default(),
    }
}

fn flatten(children: &[ElemChild], omit_names: bool, runs: &mut Vec<Formatted>) -> Result<()> {
    for child in children {
        match child {
            ElemChild::Text(run) | ElemChild::Link { text: run, .. } => runs.push(run.clone()),
            ElemChild::Elem(e)
                if omit_names
                    && (matches!(e.meta, Some(ElemMeta::Name(..)))
                        || matches!(&e.meta, Some(ElemMeta::Names(names)) if names.iter().any(|(people, _)| !people.is_empty()))) =>
                {}
            ElemChild::Elem(e) => flatten(&e.children.0, omit_names, runs)?,
            ElemChild::Markup(_) | ElemChild::Transparent { .. } => {
                anyhow::bail!("The MLA processor returned unsupported output.")
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rc36_cr210_002_an_edited_book_keeps_its_title_without_its_editor() {
        let sources = Sources::parse(
            r#"[{"id":"tides","type":"book","title":"Tide Tables","editor":[{"family":"Rao","given":"Mina"}]},
                {"id":"lee","type":"book","title":"Shore","author":[{"family":"Lee","given":"Ana"}]}]"#,
        )
        .unwrap();
        let cite = |key, page, suppress_author| Cite {
            key,
            page,
            locator: None,
            suppress_author,
        };
        let text = |group: Vec<Cite<'_>>| -> String {
            let result = render(&sources, &[group]).unwrap();
            assert!(!result.works_cited.is_empty());
            result.citations[0]
                .iter()
                .map(|r| r.text.as_str())
                .collect()
        };
        assert_eq!(text(vec![cite("tides", None, true)]), "(Tide Tables)");
        assert_eq!(
            text(vec![cite("tides", Some("12"), true)]),
            "(Tide Tables 12)"
        );
        assert_eq!(text(vec![cite("tides", Some("12"), false)]), "(Rao 12)");
        assert_eq!(text(vec![cite("lee", Some("3"), true)]), "(3)");
        let both = text(vec![
            cite("lee", Some("3"), true),
            cite("tides", Some("12"), true),
        ]);
        assert!(
            both.contains("3") && both.contains("Tide Tables 12"),
            "{both}"
        );
    }

    #[test]
    fn authorless_citation_keeps_its_title_when_author_is_suppressed() {
        let sources =
            Sources::parse(r#"[{"id":"shore","type":"book","title":"Shore Walks"}]"#).unwrap();
        for page in [None, Some("12")] {
            for suppress_author in [false, true] {
                let result = render(
                    &sources,
                    &[vec![Cite {
                        key: "shore",
                        page,
                        locator: None,
                        suppress_author,
                    }]],
                )
                .unwrap();
                let text: String = result.citations[0]
                    .iter()
                    .map(|run| run.text.as_str())
                    .collect();
                assert!(text.contains("Shore Walks"), "{text:?}");
                assert_eq!(text.contains("12"), page.is_some(), "{text:?}");
            }
        }
    }

    #[test]
    fn a_catalogue_record_has_a_works_cited_line() {
        let record = serde_json::json!({
            "type": "book",
            "title": "One Hundred Years of Solitude",
            "author": [{"family": "García Márquez", "given": "Gabriel"}],
            "publisher": "Harper Perennial",
            "issued": {"date-parts": [[2006]]},
            "x-wros-catalogue": {"openlibrary_work": "OL2W", "openlibrary_edition": "OL2M"},
        });
        let line = works_cited_line(record.as_object().unwrap()).unwrap();
        assert!(
            line.starts_with("García Márquez, Gabriel. One Hundred Years of Solitude."),
            "{line}"
        );
    }

    #[test]
    fn works_cited_uses_three_hyphens_for_a_repeated_author() {
        let sources = Sources::parse(
            r#"[
                {"id":"shore","type":"book","title":"Shore Walks",
                 "author":[{"family":"Rao","given":"Mira"}]},
                {"id":"river","type":"book","title":"River Walks",
                 "author":[{"family":"Rao","given":"Mira"}]}
            ]"#,
        )
        .unwrap();
        let cite = |key| Cite {
            key,
            page: None,
            locator: None,
            suppress_author: false,
        };
        let result = render(&sources, &[vec![cite("shore")], vec![cite("river")]]).unwrap();
        let lines: Vec<String> = result
            .works_cited
            .iter()
            .map(|runs| runs.iter().map(|run| run.text.as_str()).collect())
            .collect();
        assert_eq!(lines.len(), 2);
        assert!(lines[0].starts_with("Rao, Mira. River Walks"), "{lines:?}");
        assert!(lines[1].starts_with("---. Shore Walks"), "{lines:?}");

        // Three works by the same author (second and third both use `---.`), followed by a
        // different author that resets the substitution before the next repeated author.
        let multi = Sources::parse(
            r#"[
                {"id":"a3","type":"book","title":"West Marsh",
                 "author":[{"family":"Avery","given":"Sam"}]},
                {"id":"a1","type":"book","title":"East Marsh",
                 "author":[{"family":"Avery","given":"Sam"}]},
                {"id":"a2","type":"book","title":"North Marsh",
                 "author":[{"family":"Avery","given":"Sam"}]},
                {"id":"chen","type":"book","title":"Harbor Notes",
                 "author":[{"family":"Chen","given":"Lin"}]},
                {"id":"r1","type":"book","title":"River Walks",
                 "author":[{"family":"Rao","given":"Mira"}]},
                {"id":"r2","type":"book","title":"Shore Walks",
                 "author":[{"family":"Rao","given":"Mira"}]}
            ]"#,
        )
        .unwrap();
        let multi_result = render(
            &multi,
            &[
                vec![cite("a3")],
                vec![cite("a1")],
                vec![cite("a2")],
                vec![cite("chen")],
                vec![cite("r1")],
                vec![cite("r2")],
            ],
        )
        .unwrap();
        let multi_lines: Vec<String> = multi_result
            .works_cited
            .iter()
            .map(|runs| runs.iter().map(|run| run.text.as_str()).collect())
            .collect();
        assert_eq!(multi_lines.len(), 6);
        assert!(
            multi_lines[0].starts_with("Avery, Sam. East Marsh"),
            "{multi_lines:?}"
        );
        assert!(
            multi_lines[1].starts_with("---. North Marsh"),
            "{multi_lines:?}"
        );
        assert!(
            multi_lines[2].starts_with("---. West Marsh"),
            "{multi_lines:?}"
        );
        assert!(
            multi_lines[3].starts_with("Chen, Lin. Harbor Notes"),
            "{multi_lines:?}"
        );
        assert!(
            multi_lines[4].starts_with("Rao, Mira. River Walks"),
            "{multi_lines:?}"
        );
        assert!(
            multi_lines[5].starts_with("---. Shore Walks"),
            "{multi_lines:?}"
        );
    }

    #[test]
    fn a_library_pick_still_renders_in_a_paper() {
        // rc27's @ writes Library provenance into sources.json as an object.
        let sources = Sources::parse(
            r#"[{"id":"gardens","type":"book","title":"A History of Gardens",
                "author":[{"family":"Kim","given":"Ana"}],"issued":{"date-parts":[[2019]]},
                "x-wros-library":{"version":1,"identity":{"work_id":"w","edition_id":"e"},
                    "fingerprint":"f"}}]"#,
        )
        .unwrap();
        let cite = Cite {
            key: "gardens",
            page: Some("12"),
            locator: None,
            suppress_author: false,
        };
        let rendered = render(&sources, &[vec![cite]]).unwrap();
        assert_eq!(rendered.works_cited.len(), 1);
    }

    #[test]
    fn pages_that_are_not_consecutive_are_listed_with_commas() {
        // MLA 9: (Freud 54, 56); ranges and single pages can be mixed, as in (Freud 12–14, 20).
        let sources = Sources::parse(
            r#"[{"id":"freud","type":"book","title":"Civilization and Its Discontents",
                "author":[{"family":"Freud","given":"Sigmund"}],"issued":{"date-parts":[[1961]]}}]"#,
        )
        .unwrap();
        let cite = |page| Cite {
            key: "freud",
            page: Some(page),
            locator: None,
            suppress_author: false,
        };
        let result = render(&sources, &[vec![cite("54, 56")], vec![cite("12–14, 20")]]).unwrap();
        let plain = |runs: &[Formatted]| runs.iter().map(|r| r.text.as_str()).collect::<String>();
        assert_eq!(plain(&result.citations[0]), "(Freud 54, 56)");
        assert_eq!(plain(&result.citations[1]), "(Freud 12–14, 20)");
    }

    #[test]
    fn baron_mla_fixtures_produce_pages_and_a_styled_works_cited() {
        let sources = Sources::parse(r#"[{"id":"baron","type":"article-journal","title":"Redefining Reading: The Impact of Digital Communication Media","author":[{"family":"Baron","given":"Naomi S."}],"container-title":"PMLA","volume":"128","issue":"1","issued":{"date-parts":[[2013,1]]},"page":"193-200"}]"#).unwrap();
        let groups = vec![
            vec![Cite {
                key: "baron",
                page: Some("194"),
                locator: None,
                suppress_author: false,
            }],
            vec![Cite {
                key: "baron",
                page: Some("194"),
                locator: None,
                suppress_author: true,
            }],
            vec![Cite {
                key: "baron",
                page: None,
                locator: None,
                suppress_author: true,
            }],
        ];
        let result = render(&sources, &groups).unwrap();
        let plain = |runs: &[Formatted]| runs.iter().map(|r| r.text.as_str()).collect::<String>();
        assert_eq!(plain(&result.citations[0]), "(Baron 194)");
        assert_eq!(plain(&result.citations[1]), "(194)");
        assert_eq!(plain(&result.citations[2]), "");
        assert_eq!(result.works_cited.len(), 1);
        assert!(
            plain(&result.works_cited[0]).ends_with("vol. 128, no. 1, Jan. 2013, pp. 193–200.")
        );
        assert!(result.works_cited[0].iter().any(|r| r.text == "PMLA"
            && r.formatting.font_style == hayagriva::citationberg::FontStyle::Italic));
    }

    #[test]
    fn renders_wros_locator_chapter_literal_page_none_and_rc35_strip_compat() {
        let sources = Sources::parse(
            r#"[{"id":"rao2023","type":"book","title":"Along the Estuary",
                "author":[{"family":"Rao","given":"Mira"}],"publisher":"Harbor Press",
                "issued":{"date-parts":[[2023]]}}]"#,
        )
        .unwrap();
        let plain = |runs: &[Formatted]| runs.iter().map(|r| r.text.as_str()).collect::<String>();

        let manuscript = r#"A [@rao2023, p. 42], B [@rao2023]%%wros-locator v1 ch. 3%%, C [@rao2023]%%wros-locator v1 page "α′"%%, D [@rao2023]."#;

        // rc36 path: reads wros-locator notes before stripping.
        let rc36_prepared = super::super::PreparedCitations::from_raw(manuscript);
        let rc36_groups: Vec<Vec<Cite<'_>>> = rc36_prepared
            .markers()
            .into_iter()
            .map(|m| m.items.unwrap())
            .collect();
        let rc36 = render(&sources, &rc36_groups).unwrap();
        assert_eq!(plain(&rc36.citations[0]), "(Rao 42)");
        assert_eq!(plain(&rc36.citations[1]), "(Rao, ch. 3)");
        assert_eq!(plain(&rc36.citations[2]), "(Rao α′)");
        assert_eq!(plain(&rc36.citations[3]), "(Rao)");

        // rc35 compatibility path: today's ordinary note stripping runs first, dropping the
        // private note so chapter and literal-page markers degrade cleanly to (Rao) with the
        // exact same Works Cited entry.
        let rc35_stripped = crate::notes::strip_notes(manuscript);
        let rc35_groups: Vec<Vec<Cite<'_>>> = super::super::markers(&rc35_stripped)
            .into_iter()
            .map(|m| m.items.unwrap())
            .collect();
        let rc35 = render(&sources, &rc35_groups).unwrap();
        assert_eq!(plain(&rc35.citations[0]), "(Rao 42)");
        assert_eq!(plain(&rc35.citations[1]), "(Rao)");
        assert_eq!(plain(&rc35.citations[2]), "(Rao)");
        assert_eq!(plain(&rc35.citations[3]), "(Rao)");
        assert_eq!(
            rc36.works_cited
                .iter()
                .map(|r| plain(r))
                .collect::<Vec<_>>(),
            rc35.works_cited
                .iter()
                .map(|r| plain(r))
                .collect::<Vec<_>>()
        );
    }
}
