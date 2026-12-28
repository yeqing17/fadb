//! Parser for the bundled CHANGELOG shown by the in-app changelog page.
//!
//! The repository CHANGELOG follows a small subset of Keep a Changelog
//! markdown: `## [version] - date` release headings, `### Category`
//! subsections, `- item` bullets (optionally with indented `- ` sub-bullets),
//! plain paragraph notes and `>` asides. This module turns that into plain
//! text for rendering; it is not a general-purpose markdown parser.

use std::sync::OnceLock;

/// Number of releases shown at first and added by each "Load more" click.
pub(crate) const PAGE_SIZE: usize = 5;

/// Compiled into the executable so the page works offline and always matches
/// the shipped build.
const CHANGELOG_MARKDOWN: &str = include_str!("../../../../CHANGELOG.md");

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ChangelogEntry {
    /// Stable key for the UI state: `unreleased` or the version string.
    pub(crate) id: String,
    /// `Some("0.8.24")` for released versions, `None` for `[Unreleased]`.
    pub(crate) version: Option<String>,
    pub(crate) date: Option<String>,
    /// Paragraphs and blockquote notes shown above the categorized items.
    pub(crate) notes: Vec<String>,
    pub(crate) sections: Vec<ChangelogSection>,
}

impl ChangelogEntry {
    pub(crate) fn is_current(&self) -> bool {
        self.version.as_deref() == Some(env!("CARGO_PKG_VERSION"))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ChangelogSection {
    pub(crate) title: String,
    pub(crate) items: Vec<ChangelogItem>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ChangelogItem {
    pub(crate) text: String,
    pub(crate) children: Vec<String>,
}

/// Parsed release notes, newest first (the file's own order).
pub(crate) fn entries() -> &'static [ChangelogEntry] {
    static ENTRIES: OnceLock<Vec<ChangelogEntry>> = OnceLock::new();
    ENTRIES.get_or_init(|| parse(CHANGELOG_MARKDOWN))
}

pub(crate) fn parse(markdown: &str) -> Vec<ChangelogEntry> {
    let mut entries: Vec<ChangelogEntry> = Vec::new();
    let mut current: Option<ChangelogEntry> = None;
    let mut section: Option<usize> = None;
    let mut paragraph_open = false;

    for raw in markdown.lines() {
        let line = raw.trim_end();
        if let Some(heading) = line.strip_prefix("## ") {
            if let Some(entry) = current.take() {
                entries.push(entry);
            }
            current = Some(parse_heading(heading));
            section = None;
            paragraph_open = false;
            continue;
        }
        let Some(entry) = current.as_mut() else {
            // Title, intro and anything before the first release heading.
            continue;
        };
        if let Some(title) = line.strip_prefix("### ") {
            entry.sections.push(ChangelogSection {
                title: title.trim().to_owned(),
                items: Vec::new(),
            });
            section = Some(entry.sections.len() - 1);
            paragraph_open = false;
            continue;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            paragraph_open = false;
            continue;
        }
        if let Some(quote) = trimmed.strip_prefix('>') {
            let note = plain_text(quote.trim());
            if !note.is_empty() {
                entry.notes.push(note);
            }
            paragraph_open = false;
            continue;
        }
        if let Some(text) = trimmed.strip_prefix("- ") {
            let text = plain_text(text.trim());
            let indented = line.starts_with([' ', '\t']);
            if indented
                && let Some(section) = section.and_then(|index| entry.sections.get_mut(index))
                && let Some(item) = section.items.last_mut()
            {
                item.children.push(text);
            } else {
                let index = if let Some(index) = section {
                    index
                } else {
                    entry.sections.push(ChangelogSection {
                        title: String::new(),
                        items: Vec::new(),
                    });
                    section = Some(entry.sections.len() - 1);
                    entry.sections.len() - 1
                };
                entry.sections[index].items.push(ChangelogItem {
                    text,
                    children: Vec::new(),
                });
            }
            paragraph_open = false;
            continue;
        }
        // Plain paragraph text (used by releases without categorized items).
        let note = plain_text(trimmed);
        if note.is_empty() {
            continue;
        }
        if paragraph_open && let Some(last) = entry.notes.last_mut() {
            last.push(' ');
            last.push_str(&note);
        } else {
            entry.notes.push(note);
        }
        paragraph_open = true;
    }
    if let Some(entry) = current.take() {
        entries.push(entry);
    }
    entries.retain(|entry| !entry.notes.is_empty() || !entry.sections.is_empty());
    entries
}

fn parse_heading(text: &str) -> ChangelogEntry {
    let text = text.trim();
    let (name, remainder) = if let Some(inner) = text.strip_prefix('[') {
        match inner.split_once(']') {
            Some((name, rest)) => (name.trim().to_owned(), rest.trim()),
            None => (text.to_owned(), ""),
        }
    } else {
        match text.split_once(" - ") {
            Some((name, rest)) => (name.trim().to_owned(), rest.trim()),
            None => (text.to_owned(), ""),
        }
    };
    let date = remainder.trim_start_matches('-').trim();
    let date = (!date.is_empty()).then(|| date.to_owned());
    let unreleased = name.eq_ignore_ascii_case("unreleased");
    let id = if unreleased {
        "unreleased".to_owned()
    } else {
        name.clone()
    };
    ChangelogEntry {
        id,
        version: if unreleased { None } else { Some(name) },
        date,
        notes: Vec::new(),
        sections: Vec::new(),
    }
}

/// Strips the tiny amount of inline markdown the CHANGELOG uses so the text
/// can be shown literally.
fn plain_text(input: &str) -> String {
    input.replace('`', "").replace("**", "")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_the_bundled_changelog_into_released_entries() {
        let entries = entries();
        let first = entries.first().expect("changelog has entries");
        match first.version.as_deref() {
            None => {
                assert_eq!(first.id, "unreleased");
                assert!(!first.is_current());
            }
            Some(version) => {
                assert_eq!(version, env!("CARGO_PKG_VERSION"));
                assert!(first.is_current());
            }
        }
        let current = entries
            .iter()
            .find(|entry| entry.is_current())
            .expect("the running version is documented");
        assert_eq!(current.version.as_deref(), Some(env!("CARGO_PKG_VERSION")));
        assert!(current.date.is_some());
        let released = entries
            .iter()
            .filter(|entry| entry.version.is_some())
            .count();
        assert!(
            released >= 27,
            "expected the full release history, got {released}"
        );
        assert!(
            entries
                .iter()
                .all(|entry| !entry.sections.is_empty() || !entry.notes.is_empty())
        );
        assert!(
            entries
                .iter()
                .filter(|entry| entry.version.is_some())
                .all(|entry| entry.date.is_some())
        );
        assert!(entries.iter().filter(|entry| entry.is_current()).count() == 1);
        assert!(
            entries
                .iter()
                .all(|entry| !entry.is_current() || entry.version.is_some())
        );
    }

    #[test]
    fn keeps_sections_items_and_nested_bullets() {
        let entries = entries();
        let entry = entries
            .iter()
            .find(|entry| entry.version.as_deref() == Some("0.8.24"))
            .expect("0.8.24 entry");
        assert_eq!(entry.date.as_deref(), Some("2026-12-28"));
        let titles: Vec<&str> = entry
            .sections
            .iter()
            .map(|section| section.title.as_str())
            .collect();
        assert_eq!(titles, ["变更", "新增", "修复"]);
        assert!(
            entry
                .notes
                .iter()
                .any(|note| note.contains("0.8.x 系列的最后一个版本"))
        );
        assert!(
            entry
                .sections
                .iter()
                .all(|section| !section.items.is_empty())
        );

        let old = entries
            .iter()
            .find(|entry| entry.version.as_deref() == Some("0.8.16"))
            .expect("0.8.16 entry");
        let fixes = old
            .sections
            .iter()
            .find(|section| section.title == "修复")
            .expect("0.8.16 fix section");
        assert_eq!(fixes.items.len(), 1);
        assert_eq!(fixes.items[0].children.len(), 6);
        assert!(fixes.items[0].children[0].contains("切换目录时立即清空"));
    }

    #[test]
    fn keeps_paragraph_only_releases() {
        let entries = entries();
        let entry = entries
            .iter()
            .find(|entry| entry.version.as_deref() == Some("0.8.11"))
            .expect("0.8.11 entry");
        assert!(entry.sections.is_empty());
        assert!(entry.notes.iter().any(|note| note.contains("无功能变化")));
    }

    #[test]
    fn strips_inline_markdown_from_display_text() {
        let entries = parse(
            "## [1.2.0] - 2026-01-02\n\n### 修复\n\n- 修复 `app.rs` 里的 **问题**\n  - 嵌套 `child.rs`\n",
        );
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].id, "1.2.0");
        assert_eq!(entries[0].date.as_deref(), Some("2026-01-02"));
        assert_eq!(entries[0].sections[0].title, "修复");
        assert_eq!(
            entries[0].sections[0].items[0].text,
            "修复 app.rs 里的 问题"
        );
        assert_eq!(entries[0].sections[0].items[0].children, ["嵌套 child.rs"]);
    }
}
