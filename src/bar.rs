//! The one bar at the bottom of the window. It shows the most important thing
//! about the focused pane, and never more than one.
use super::commands::Id;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Tone {
    Plain,
    /// Nothing happened, and this is why.
    Note,
    Good,
    Busy,
    Warning,
    Error,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Message {
    pub(super) tone: Tone,
    /// Shown in bold before the text.
    pub(super) strong: String,
    pub(super) text: String,
    pub(super) actions: &'static [(Id, &'static str)],
    pub(super) dismiss: bool,
}

const RECOVER: &[(Id, &str)] = &[(Id::Reload, "Reload"), (Id::Recover, "Find parent")];

/// A line about what just happened, or why nothing did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Notice {
    text: String,
    tone: Tone,
}

impl Notice {
    /// An answer that is no success, such as why a command cannot run.
    pub(super) fn note(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            tone: Tone::Note,
        }
    }
}

impl<T: Into<String>> From<T> for Notice {
    fn from(text: T) -> Self {
        Self {
            text: text.into(),
            tone: Tone::Good,
        }
    }
}

impl std::ops::Deref for Notice {
    type Target = str;

    fn deref(&self) -> &str {
        &self.text
    }
}

/// What the bar knows about the focused tab.
#[derive(Clone, Default)]
pub(super) struct Facts {
    /// The window waits for running changes before it closes.
    pub(super) closing: bool,
    pub(super) error: Option<String>,
    /// A change that did not work out, in any tab.
    pub(super) failure: Option<String>,
    /// What keys do while the sidebar has them.
    pub(super) sidebar: Option<String>,
    /// More about a search.
    pub(super) cover: Option<String>,
    pub(super) loading: bool,
    /// A listing is on screen.
    pub(super) listed: bool,
    pub(super) stale: bool,
    pub(super) notice: Option<Notice>,
    pub(super) count: usize,
    /// How many of them a filter shows.
    pub(super) shown: Option<usize>,
    /// Settings that change what is listed, such as hidden files.
    pub(super) flags: Vec<String>,
    /// How many items are selected and how large they are, if there are several.
    pub(super) several: Option<(String, String)>,
    /// The selected name with its size and date, when the pane is too narrow
    /// to show them in full.
    pub(super) item: Option<(String, String)>,
}

fn message(tone: Tone, text: impl Into<String>) -> Message {
    Message {
        tone,
        strong: String::new(),
        text: text.into(),
        actions: &[],
        dismiss: false,
    }
}

impl Facts {
    /// Highest priority first.
    pub(super) fn message(self) -> Message {
        if self.closing {
            return Message {
                strong: "Closing soon.".into(),
                ..message(
                    Tone::Busy,
                    "Ferrum waits for running changes. Press a key or click to stay.",
                )
            };
        }
        if let Some(error) = self.error {
            // An unavailable folder keeps its way out next to the reason.
            return Message {
                actions: if self.stale && !self.loading {
                    RECOVER
                } else {
                    &[]
                },
                dismiss: true,
                ..message(Tone::Error, error)
            };
        }
        if let Some(failure) = self.failure {
            return Message {
                dismiss: true,
                ..message(Tone::Error, failure)
            };
        }
        // An answer to a key press comes before the help.
        if let (Some(help), None) = (self.sidebar, &self.notice) {
            return message(Tone::Plain, help);
        }
        if let Some(cover) = self.cover {
            return message(Tone::Plain, cover);
        }
        if self.loading {
            return message(Tone::Busy, "Reading folder…");
        }
        if self.stale {
            return Message {
                strong: "Folder unavailable.".into(),
                actions: RECOVER,
                ..message(
                    Tone::Warning,
                    if self.listed {
                        "This is the last listing. Edits are off."
                    } else {
                        "Reload it or go to another folder."
                    },
                )
            };
        }
        if let Some(notice) = self.notice {
            return message(notice.tone, notice.text);
        }
        if let Some((count, size)) = self.several {
            let size = Some(size).filter(|size| !size.is_empty());
            let parts: Vec<_> = size.into_iter().chain(self.flags).collect();
            return Message {
                strong: count,
                ..message(Tone::Plain, parts.join("  ·  "))
            };
        }
        if let (Some((name, facts)), true) = (self.item, self.flags.is_empty()) {
            return Message {
                strong: name,
                ..message(Tone::Plain, facts)
            };
        }
        let count = match self.shown {
            Some(shown) => format!("{} of {} shown", grouped(shown), grouped(self.count)),
            None => items(self.count),
        };
        let parts: Vec<_> = std::iter::once(count).chain(self.flags).collect();
        message(Tone::Plain, parts.join("  ·  "))
    }
}

pub(super) fn items(count: usize) -> String {
    match count {
        1 => "1 item".into(),
        n => format!("{} items", grouped(n)),
    }
}

/// Some of these names, and how many more there are: "a, b and 3 more".
pub(super) fn names(names: &[String], most: usize) -> String {
    let more = names.len().saturating_sub(most);
    // A single name says more than "1 more".
    let shown = if more == 1 {
        names.len()
    } else {
        names.len() - more
    };
    let (shown, more) = (&names[..shown], names.len() - shown);
    match shown {
        _ if more > 0 => format!("{} and {} more", shown.join(", "), grouped(more)),
        [] => String::new(),
        [one] => one.clone(),
        [first @ .., last] => format!("{} and {last}", first.join(", ")),
    }
}

pub(super) fn grouped(number: usize) -> String {
    let digits = number.to_string();
    let mut text = String::new();
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            text.push(',');
        }
        text.push(digit);
    }
    text
}

/// Shortcuts shown while ⌘ is held.
pub(super) fn hints(split: bool, width: f32) -> Vec<(Id, &'static str)> {
    let mut hints = if split {
        vec![
            (Id::CopyTo, "Copy"),
            (Id::MoveTo, "Move"),
            (Id::Follow, "Follow"),
            (Id::Split, "One pane"),
            (Id::GoTo, "Go to folder"),
            (Id::Commands, "Commands"),
        ]
    } else {
        vec![
            (Id::GoTo, "Go to folder"),
            (Id::Filter, "Filter"),
            (Id::Search, "Search"),
            (Id::CopyTo, "Copy"),
            (Id::Split, "Two panes"),
            (Id::Commands, "Commands"),
        ]
    };
    if width < 540. {
        // Follow needs a wider window anyway.
        hints.retain(|(id, _)| !matches!(id, Id::MoveTo | Id::Follow | Id::Filter));
        if !split {
            hints.retain(|(id, _)| *id != Id::CopyTo);
        }
    }
    if width >= 740. {
        hints.push((Id::OpenBeside, "Open in other pane"));
    }
    hints
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_most_important_message_wins() {
        let mut facts = Facts {
            closing: true,
            error: Some("Copy failed".into()),
            failure: Some("photo did not reach Work".into()),
            sidebar: None,
            cover: Some("3 found".into()),
            loading: true,
            listed: true,
            stale: true,
            notice: Some("Copied".into()),
            count: 2,
            shown: None,
            flags: vec!["Hidden files shown".into()],
            several: Some(("2 items selected".into(), "12 KB".into())),
            item: Some(("notes.txt".into(), "12 KB".into())),
        };
        let say = |facts: &Facts| facts.clone().message();
        assert_eq!(say(&facts).strong, "Closing soon.");
        facts.closing = false;
        assert_eq!(
            (say(&facts).tone, say(&facts).text.as_str()),
            (Tone::Error, "Copy failed")
        );
        facts.error = None;
        assert_eq!(say(&facts).text, "photo did not reach Work");
        assert!(say(&facts).dismiss);
        facts.failure = None;
        assert_eq!(say(&facts).text, "3 found");
        facts.cover = None;
        assert_eq!(say(&facts).tone, Tone::Busy);
        facts.loading = false;
        assert_eq!(
            (say(&facts).tone, say(&facts).actions),
            (Tone::Warning, RECOVER)
        );
        facts.stale = false;
        assert_eq!(
            (say(&facts).tone, say(&facts).text.as_str()),
            (Tone::Good, "Copied")
        );
        // A refusal has no tick.
        facts.notice = Some(Notice::note("Copy is not available."));
        assert_eq!(say(&facts).tone, Tone::Note);
        facts.notice = None;
        assert_eq!(say(&facts).strong, "2 items selected");
        assert_eq!(say(&facts).text, "12 KB  ·  Hidden files shown");
        facts.several = Some(("2 items selected".into(), String::new()));
        assert_eq!(say(&facts).text, "Hidden files shown");
        facts.several = None;
        assert_eq!(say(&facts).text, "2 items  ·  Hidden files shown");
        facts.flags.clear();
        assert_eq!(say(&facts).strong, "notes.txt");
        assert_eq!(say(&facts).text, "12 KB");
        facts.item = None;
        facts.count = 1;
        assert_eq!(say(&facts).text, "1 item");
        facts.count = 1_200;
        facts.shown = Some(3);
        assert_eq!(say(&facts).text, "3 of 1,200 shown");
    }

    #[test]
    fn a_failed_folder_keeps_its_way_out() {
        let failed = Facts {
            error: Some("Could not read folder".into()),
            stale: true,
            ..Facts::default()
        };
        assert_eq!(failed.clone().message().actions, RECOVER);
        // While a reload runs there is nothing to press yet.
        let retrying = Facts {
            loading: true,
            ..failed.clone()
        };
        assert!(retrying.message().actions.is_empty());
        let elsewhere = Facts {
            stale: false,
            ..failed
        };
        let message = elsewhere.message();
        assert!(message.actions.is_empty() && message.dismiss);
    }

    #[test]
    fn long_lists_of_names_are_cut() {
        let list = |count: usize| -> Vec<_> { ["a", "b", "c", "d", "e"][..count].to_vec() };
        for (count, text) in [
            (0, ""),
            (1, "a"),
            (2, "a and b"),
            (3, "a, b and c"),
            (4, "a, b, c and d"),
            (5, "a, b, c and 2 more"),
        ] {
            let list: Vec<_> = list(count).into_iter().map(str::to_owned).collect();
            assert_eq!(names(&list, 3), text);
        }
    }

    #[test]
    fn large_counts_are_grouped() {
        for (number, text) in [
            (0, "0"),
            (999, "999"),
            (1_000, "1,000"),
            (100_000, "100,000"),
        ] {
            assert_eq!(grouped(number), text);
        }
    }

    #[test]
    fn hints_have_shortcuts_and_fit_narrow_windows() {
        for split in [false, true] {
            for width in [480., 600., 860.] {
                let hints = hints(split, width);
                assert!(hints
                    .iter()
                    .all(|(id, _)| !id.command().shortcut().is_empty()));
                assert!(hints.len() <= if width < 540. { 4 } else { 7 });
                assert!(hints.iter().any(|(id, _)| *id == Id::Commands));
            }
        }
    }
}
