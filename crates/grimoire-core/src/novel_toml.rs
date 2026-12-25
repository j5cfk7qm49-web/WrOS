//! The project's settings, read kindly: a value of the wrong kind is that one setting left as
//! usual, never a reason to lose the others.

use toml::Value;

/// A single value as somebody would say it: 11, "11" and 11.0 are all 11.
fn plain(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => Some(s.clone()),
        Value::Integer(n) => Some(n.to_string()),
        Value::Float(x) => Some(x.to_string()),
        Value::Datetime(d) => Some(d.to_string()),
        Value::Boolean(_) | Value::Array(_) | Value::Table(_) => None,
    }
}

/// The words of a setting. A number or a date without its quotes counts: an
/// ISBN typed as a number is still that ISBN.
pub(crate) fn words(v: &Value, key: &str) -> Option<String> {
    v.get(key).and_then(plain)
}

pub(crate) fn figure(v: &Value, key: &str) -> Option<f64> {
    let words = words(v, key)?.replace([',', '_'], "");
    words.trim().parse().ok().filter(|n: &f64| n.is_finite())
}

pub(crate) fn yes(v: &Value, key: &str) -> Option<bool> {
    match v.get(key)? {
        Value::Boolean(b) => Some(*b),
        Value::String(s) => match s.trim().to_lowercase().as_str() {
            "true" | "yes" | "on" => Some(true),
            "false" | "no" | "off" => Some(false),
            _ => None,
        },
        _ => None,
    }
}

/// A list, or one string with the items in it, split where `between` says.
pub(crate) fn items(v: &Value, key: &str, between: char) -> Vec<String> {
    match v.get(key) {
        Some(Value::Array(a)) => a.iter().filter_map(plain).collect(),
        Some(one) => plain(one)
            .unwrap_or_default()
            .split(between)
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect(),
        None => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use crate::project::ProjectMeta;

    #[test]
    fn one_value_of_the_wrong_kind_never_loses_the_others() {
        let m: ProjectMeta = toml::from_str(
            "title = 1984\ntarget_words = \"80,000\"\ndaily_target = [1]\nauthor = \"Ada\"\n\
             [contact]\nlegal_name = \"Ada Quill\"\nphone = 5550100\n\
             [ebook]\nlanguage = \"fr\"\nisbn = 9780306406157\npublished = 2027-03-01\n\
             series_number = \"2\"\nsubjects = \"Fantasy, Sea stories\"\ndescription = \"A blurb\"\n\
             cover = [\"no\"]\n\
             [paperback]\ntrim = \"5x8\"\nsize = \"10.5\"\ndrop_cap = \"yes\"\nfont = \"Georgia\"\n",
        )
        .unwrap();
        assert_eq!((m.title.as_str(), m.author.as_str()), ("1984", "Ada"));
        assert_eq!((m.target_words, m.daily_target), (80_000, 1_000));
        assert_eq!(m.contact.phone, "5550100");
        let e = &m.ebook;
        assert_eq!((e.language(), e.description.as_str()), ("fr", "A blurb"));
        assert_eq!(e.isbn, "9780306406157");
        assert_eq!(e.published, "2027-03-01");
        assert_eq!(e.series_number, Some(2.0));
        assert_eq!(e.subjects, ["Fantasy", "Sea stories"]);
        assert_eq!(e.cover, "");
        let p = &m.paperback;
        assert_eq!((p.trim.as_str(), p.font.as_str()), ("5x8", "Georgia"));
        assert_eq!((p.size, p.drop_cap), (10.5, true));
        assert_eq!(p.ornament, "* * *", "what isn't there is as usual");
    }
}
