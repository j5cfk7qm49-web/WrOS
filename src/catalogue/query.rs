//! Classification and identifier validation for catalogue queries.

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Query {
    Isbn(String),
    Doi(String),
    Address(String),
    Text(String),
}

pub fn classify(line: &str) -> Option<Query> {
    let line = line.trim();
    // Fewer than 3 characters (spaces aside) is not a search yet.
    line.chars().filter(|c| !c.is_whitespace()).nth(2)?;
    if let Some(id) = isbn(line) {
        return Some(Query::Isbn(id));
    }
    if let Some(id) = doi(line) {
        return Some(Query::Doi(id));
    }
    if is_address(line) {
        return Some(Query::Address(line.to_owned()));
    }
    Some(Query::Text(line.to_owned()))
}

pub fn isbn(input: &str) -> Option<String> {
    let digits: String = input
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '-')
        .map(|c| c.to_ascii_uppercase())
        .collect();
    valid_isbn(&digits).then_some(digits)
}

pub fn doi(input: &str) -> Option<String> {
    let input = input.trim();
    let doi = strip_doi_resolver(input).unwrap_or(input);
    let doi = if doi
        .get(..4)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("doi:"))
    {
        &doi[4..]
    } else {
        doi
    }
    .trim();
    let (prefix, suffix) = doi.split_once('/')?;
    let digits = prefix.strip_prefix("10.")?;
    let valid = (4..=9).contains(&digits.len())
        && digits.bytes().all(|b| b.is_ascii_digit())
        && !suffix.is_empty()
        && doi.len() <= 256
        && !doi.chars().any(|c| c.is_whitespace() || c.is_control());
    valid.then(|| doi.to_owned())
}

fn strip_doi_resolver(input: &str) -> Option<&str> {
    let (scheme, rest) = input.split_once("://")?;
    if !scheme.eq_ignore_ascii_case("https") && !scheme.eq_ignore_ascii_case("http") {
        return None;
    }
    let (authority, path) = rest.split_once('/')?;
    if authority.contains('@') || !authority.eq_ignore_ascii_case("doi.org") {
        return None;
    }
    Some(path)
}

fn is_address(input: &str) -> bool {
    let Some((scheme, _)) = input.split_once("://") else {
        return false;
    };
    scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https")
}

pub fn address_has_userinfo(input: &str) -> bool {
    let Some((_, rest)) = input.split_once("://") else {
        return false;
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    authority.contains('@')
}

fn valid_isbn(value: &str) -> bool {
    let length = value.len();
    let modulus = match length {
        10 => 11,
        13 => 10,
        _ => return false,
    };
    let mut checksum = 0;
    for (index, digit) in value.bytes().enumerate() {
        let number = match digit {
            b'0'..=b'9' => usize::from(digit - b'0'),
            b'X' if length == 10 && index == 9 => 10,
            _ => return false,
        };
        checksum += number
            * if length == 10 {
                10 - index
            } else {
                1 + 2 * (index % 2)
            };
    }
    checksum.is_multiple_of(modulus)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classify_recognises_each_kind() {
        assert_eq!(
            classify("978-0-14-032872-1"),
            Some(Query::Isbn("9780140328721".into()))
        );
        assert_eq!(
            classify("0140621806"),
            Some(Query::Isbn("0140621806".into()))
        );
        assert_eq!(
            classify("978-0-14-032872-2"),
            Some(Query::Text("978-0-14-032872-2".into()))
        );
        assert_eq!(
            classify("doi:10.2307/40149212"),
            Some(Query::Doi("10.2307/40149212".into()))
        );
        assert_eq!(
            classify("https://doi.org/10.2307/40149212"),
            Some(Query::Doi("10.2307/40149212".into()))
        );
        assert_eq!(
            classify("https://example.com/a"),
            Some(Query::Address("https://example.com/a".into()))
        );
        assert_eq!(
            classify("le guin dispossessed"),
            Some(Query::Text("le guin dispossessed".into()))
        );
        assert_eq!(classify("le"), None);
    }

    #[test]
    fn cr264_4972257940_doi_resolver_is_case_insensitive_without_userinfo() {
        assert_eq!(
            classify("https://DOI.ORG/10.2307/40149212"),
            Some(Query::Doi("10.2307/40149212".into()))
        );
        assert_eq!(doi("https://user@doi.org/10.2307/40149212"), None);
    }

    #[test]
    fn non_ascii_query_does_not_panic_in_doi() {
        assert_eq!(doi("café"), None);
        assert_eq!(classify("café"), Some(Query::Text("café".to_owned())));
        assert_eq!(doi("DoI:10.1234/abc"), Some("10.1234/abc".to_owned()));
    }
}
