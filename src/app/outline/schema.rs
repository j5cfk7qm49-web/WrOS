//! Types and fields, Incomplete items, Conflicts and the permitted-values
//! preview, as Outline panels (Brain session 11).

use grimoire_brain::bounded_store::{
    IncompleteItem, ItemSchema, PagedBrain, PermittedValuesPreview, ValueConflict,
};
use grimoire_brain::graph::fields::ValueKind;
use grimoire_brain::model::NodeId;
use ratatui::crossterm::event::KeyCode;

use super::Outline;
use super::connections::{Panel, Purpose, View};

pub(super) enum SchemaView {
    Types {
        item: NodeId,
        schema: ItemSchema,
    },
    Incomplete(Vec<IncompleteItem>),
    /// Each conflicting value, with one row per version.
    Conflicts(Vec<ValueConflict>),
    Permitted(Box<PermittedValuesPreview>),
}

/// What a key in a schema panel does next.
pub(super) struct Step {
    notice: Option<String>,
    then: Then,
}

enum Then {
    Nothing,
    Ask(Purpose, String),
    Replace(Panel),
    Push(Panel),
    Back,
}

impl Step {
    fn say(notice: impl Into<String>) -> Self {
        Self {
            notice: Some(notice.into()),
            then: Then::Nothing,
        }
    }

    fn then(then: Then) -> Self {
        Self { notice: None, then }
    }

    pub(super) fn apply(
        self,
        outline: &mut Outline,
        store: &mut PagedBrain,
    ) -> anyhow::Result<Option<String>> {
        match self.then {
            Then::Nothing => {}
            Then::Ask(purpose, text) => {
                if let Some(panel) = &mut outline.panel {
                    panel.ask(purpose, &text);
                }
            }
            Then::Replace(mut panel) => {
                if let Some(old) = outline.panel.take() {
                    panel.back = old.back;
                }
                outline.panel = Some(panel);
            }
            Then::Push(mut panel) => {
                panel.back = outline.panel.take().map(Box::new);
                outline.panel = Some(panel);
            }
            Then::Back => {
                let mut back = outline
                    .panel
                    .take()
                    .and_then(|panel| panel.back)
                    .map(|back| *back);
                // Types and fields shows what was just saved.
                if let Some(Panel {
                    view: View::Schema(SchemaView::Types { item, schema }),
                    ..
                }) = &mut back
                {
                    *schema = store.item_schema(*item).map_err(anyhow::Error::msg)?;
                }
                outline.panel = back;
            }
        }
        Ok(self.notice)
    }
}

pub(super) fn field_kind(name: &str) -> anyhow::Result<ValueKind> {
    Ok(match name.trim().to_lowercase().as_str() {
        "" | "text" => ValueKind::Text,
        "number" => ValueKind::Number,
        "date" => ValueKind::Date,
        "url" | "link to a page" => ValueKind::Url,
        other => anyhow::bail!("{other} isn't a kind here. Use text, number, date or url"),
    })
}

pub(super) fn types_panel(store: &mut PagedBrain, item: NodeId) -> anyhow::Result<Panel> {
    let schema = store.item_schema(item).map_err(anyhow::Error::msg)?;
    Ok(Panel::new(
        "Types and fields",
        View::Schema(SchemaView::Types { item, schema }),
    ))
}

pub(super) fn incomplete_panel(store: &mut PagedBrain) -> anyhow::Result<Panel> {
    let rows = store.incomplete_items().map_err(anyhow::Error::msg)?;
    Ok(Panel::new(
        "Incomplete items",
        View::Schema(SchemaView::Incomplete(rows)),
    ))
}

pub(super) fn conflicts_panel(store: &mut PagedBrain) -> anyhow::Result<Panel> {
    let rows = store.value_conflicts().map_err(anyhow::Error::msg)?;
    Ok(Panel::new(
        "Conflicts",
        View::Schema(SchemaView::Conflicts(rows)),
    ))
}

pub(super) fn permitted_panel(preview: PermittedValuesPreview) -> Panel {
    Panel::new(
        format!("Permitted values for {}", preview.field_name),
        View::Schema(SchemaView::Permitted(Box::new(preview))),
    )
}

impl SchemaView {
    pub(super) fn rows(&self) -> usize {
        self.lines().len()
    }

    /// Which conflict and version a Conflicts row is.
    fn conflict_at(rows: &[ValueConflict], index: usize) -> Option<(usize, usize)> {
        let mut seen = 0;
        for (which, conflict) in rows.iter().enumerate() {
            if index < seen + conflict.versions.len() {
                return Some((which, index - seen));
            }
            seen += conflict.versions.len();
        }
        None
    }

    pub(super) fn lines(&self) -> Vec<String> {
        match self {
            Self::Types { schema, .. } => {
                let mut lines = vec![if schema.types.is_empty() {
                    "No type yet. T adds one, like Interview.".to_owned()
                } else {
                    format!("Types: {}", schema.types.join(", "))
                }];
                for field in &schema.fields {
                    let value = if field.values.is_empty() {
                        "(empty)".to_owned()
                    } else {
                        field.values.join(" · ")
                    };
                    let mut line = format!("{}: {value}", field.name);
                    if field.incomplete {
                        line.push_str(" · needed");
                    } else if field.essential {
                        line.push_str(" · essential");
                    }
                    if !field.shown {
                        line.push_str(" · hidden");
                    }
                    for problem in &field.problems {
                        line.push_str(&format!(" · {problem}"));
                    }
                    lines.push(line);
                }
                lines
            }
            Self::Incomplete(rows) if rows.is_empty() => {
                vec!["Every note has its essential values.".into()]
            }
            Self::Incomplete(rows) => rows
                .iter()
                .map(|row| format!("{} · needs {}", row.title, row.missing.join(", ")))
                .collect(),
            Self::Conflicts(rows) if rows.is_empty() => {
                vec!["No conflicts. Every value agrees.".into()]
            }
            Self::Conflicts(rows) => rows
                .iter()
                .flat_map(|row| {
                    row.versions.iter().map(move |version| {
                        format!("{} · {}: {version}", row.title, row.field_name)
                    })
                })
                .collect(),
            Self::Permitted(preview) => {
                let mut lines = vec![
                    format!(
                        "Allow only: {}",
                        if preview.permitted.is_empty() {
                            "any value".to_owned()
                        } else {
                            preview.permitted.join(", ")
                        }
                    ),
                    match preview.exceptions() {
                        0 => "Every value already fits. Nothing is flagged.".to_owned(),
                        1 => "1 value doesn't fit. It's kept and flagged.".to_owned(),
                        count => format!("{count} values don't fit. They're kept and flagged."),
                    },
                ];
                for value in &preview.affected {
                    let mark = if value.exception { "flagged" } else { "fits" };
                    lines.push(format!("{} · {} · {mark}", value.title, value.value));
                }
                if preview.truncated {
                    lines.push("More notes are affected than fit here.".into());
                }
                lines
            }
        }
    }

    pub(super) fn hint(&self) -> &'static str {
        match self {
            Self::Types { .. } => {
                " Enter Set value   T Add type   F Add field   P Permitted values   Esc Back"
            }
            Self::Incomplete(_) => " Enter Fill in   Esc Back",
            Self::Conflicts(_) => " Enter Keep this version   Esc Back",
            Self::Permitted(_) => " Enter Save this change   Esc Back without saving",
        }
    }

    pub(super) fn key(
        &mut self,
        store: &mut PagedBrain,
        code: KeyCode,
        selected: usize,
    ) -> anyhow::Result<Step> {
        Ok(match self {
            Self::Types { item, schema } => {
                let item = *item;
                // Row 0 is the types line; fields follow.
                let field = selected.checked_sub(1).and_then(|at| schema.fields.get(at));
                match code {
                    KeyCode::Char('t') => Step::then(Then::Ask(Purpose::Type(item), String::new())),
                    KeyCode::Char('f') => {
                        let owner = schema.types.first().cloned().unwrap_or_default();
                        Step::then(Then::Ask(Purpose::Field(item), format!("{owner} / ")))
                    }
                    KeyCode::Enter => match field {
                        Some(field) => Step::then(Then::Ask(
                            Purpose::Value(item, field.field),
                            field.values.first().cloned().unwrap_or_default(),
                        )),
                        None => Step::say("Choose a field to fill in."),
                    },
                    KeyCode::Char('p') => match field {
                        Some(field) => {
                            Step::then(Then::Ask(Purpose::Permitted(field.field), String::new()))
                        }
                        None => Step::say("Choose a field first."),
                    },
                    _ => Step::then(Then::Nothing),
                }
            }
            Self::Incomplete(rows) => match (code, rows.get(selected)) {
                (KeyCode::Enter, Some(row)) => {
                    Step::then(Then::Push(types_panel(store, row.item)?))
                }
                _ => Step::then(Then::Nothing),
            },
            Self::Conflicts(rows) => match (code, Self::conflict_at(rows, selected)) {
                (KeyCode::Enter, Some((which, version))) => {
                    let conflict = rows[which].clone();
                    store
                        .resolve_value_conflict(&conflict, version)
                        .map_err(anyhow::Error::msg)?;
                    Step {
                        notice: Some(format!(
                            "Kept {} for {}.",
                            conflict.versions[version], conflict.field_name
                        )),
                        then: Then::Replace(conflicts_panel(store)?),
                    }
                }
                _ => Step::then(Then::Nothing),
            },
            Self::Permitted(preview) => match code {
                KeyCode::Enter => match store.apply_permitted_values(preview) {
                    Ok(()) => Step {
                        notice: Some(format!(
                            "Saved. {} keeps its values; any that don't fit are flagged.",
                            preview.field_name
                        )),
                        then: Then::Back,
                    },
                    Err(error) => Step::say(error.to_string()),
                },
                _ => Step::then(Then::Nothing),
            },
        })
    }
}
