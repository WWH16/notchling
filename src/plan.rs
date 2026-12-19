//! A plan Claude presents, read from its Markdown for a card with the steps to tick.

use crate::protocol::Decision;

/// Claude's plan, as the card shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    /// The heading it opens with; empty when that says nothing about this plan.
    pub title: String,
    /// What it will do, one by one; empty when it does not read as a list of steps.
    pub steps: Vec<Step>,
    /// All of it, as Claude wrote it.
    pub text: String,
}

/// One step of a [`Plan`], which the user may take out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    pub label: String,
    pub wanted: bool,
}

/// How a line of a plan may stand for a step.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// "### 1. Read the tokens".
    Heading,
    /// "1. Read the tokens".
    Number,
    /// "- Read the tokens".
    Bullet,
}

/// Words in a heading over the part of a plan that lists what will be done.
const STEPS_HEADINGS: [&str; 6] = ["step", "change", "implement", "approach", "task", "to do"];

/// Headings that could open any plan, so they name none.
const PLAIN_TITLES: [&str; 5] = ["plan", "context", "overview", "summary", "steps"];

/// Words that number a step, as in "Step 1: Read the tokens".
const STEP_WORDS: [&str; 3] = ["step ", "phase ", "task "];

impl Plan {
    /// Reads `text`, Claude's plan in Markdown.
    // ponytail: goes by how Claude tends to write its plans, not by all of Markdown; one
    // that reads as no list of steps is shown whole.
    #[must_use]
    pub fn parse(text: &str) -> Self {
        let mut title = None;
        let mut found: Vec<(Kind, bool, String)> = Vec::new();
        // The level of the heading over the steps, while inside its part.
        let mut steps_level = None;
        let mut fenced = false;
        for line in text.lines() {
            let trimmed = line.trim();
            if trimmed.starts_with("```") {
                fenced = !fenced;
                continue;
            }
            if fenced || trimmed.is_empty() {
                continue;
            }
            let level = trimmed.len() - trimmed.trim_start_matches('#').len();
            if let Some(heading) = trimmed[level..].strip_prefix(' ').filter(|_| level > 0) {
                if numbered(heading).is_some() {
                    found.push((Kind::Heading, true, label(heading)));
                } else if steps_level.is_none_or(|over| level <= over) {
                    let lower = heading.to_lowercase();
                    let over_steps = STEPS_HEADINGS.iter().any(|name| lower.contains(name));
                    steps_level = over_steps.then_some(level);
                }
                title.get_or_insert_with(|| plan_title(heading));
                continue;
            }
            // Only the plan's first line can be its title.
            title.get_or_insert_default();
            // What is set in belongs to the step above it.
            if line.starts_with([' ', '\t']) {
                continue;
            }
            let bullet = ["- ", "* "]
                .into_iter()
                .find_map(|mark| trimmed.strip_prefix(mark));
            if let Some(item) = bullet {
                found.push((Kind::Bullet, steps_level.is_some(), label(item)));
            } else if numbered(trimmed).is_some() {
                found.push((Kind::Number, steps_level.is_some(), label(trimmed)));
            }
        }

        let steps = [
            (Kind::Heading, true),
            (Kind::Number, true),
            (Kind::Bullet, true),
            (Kind::Number, false),
        ]
        .into_iter()
        .map(|(kind, under_steps)| -> Vec<Step> {
            found
                .iter()
                .filter(|item| (item.0, item.1) == (kind, under_steps))
                .map(|item| Step {
                    label: item.2.clone(),
                    wanted: true,
                })
                .collect()
        })
        // A lone item is a remark, not a list of steps.
        .find(|steps| steps.len() > 1)
        .unwrap_or_default();

        Self {
            title: title.unwrap_or_default(),
            steps,
            text: text.trim().to_owned(),
        }
    }

    /// Takes step `index` out, or puts it back.
    pub fn toggle(&mut self, index: usize) {
        if let Some(step) = self.steps.get_mut(index) {
            step.wanted = !step.wanted;
        }
    }

    /// The main button's label: "Approve" with every step wanted, else what it sends the
    /// plan back without, such as "Send back without step 4".
    #[must_use]
    pub fn answer_label(&self) -> String {
        let out: Vec<usize> = (1..)
            .zip(&self.steps)
            .filter(|(_, step)| !step.wanted)
            .map(|(number, _)| number)
            .collect();
        match out[..] {
            [] => "Approve".to_owned(),
            [one] => format!("Send back without step {one}"),
            [one, two] => format!("Send back without steps {one} and {two}"),
            _ => format!("Send back without {} steps", out.len()),
        }
    }

    /// What the main button answers.
    #[must_use]
    pub fn answer(&self) -> Decision {
        let steps: Vec<String> = self
            .steps
            .iter()
            .filter(|step| !step.wanted)
            .map(|step| step.label.clone())
            .collect();
        if steps.is_empty() {
            Decision::Allow
        } else {
            Decision::WithoutSteps { steps }
        }
    }
}

/// The plan's name from its first heading, without a leading "Plan:".
fn plan_title(heading: &str) -> String {
    let title = plain(heading);
    let named = title
        .split_once([':', '–', '—'])
        .filter(|(before, after)| {
            before.to_lowercase().contains("plan") && !after.trim().is_empty()
        })
        .map(|(_, after)| after.trim().to_owned());
    let title = named.unwrap_or(title);
    if PLAIN_TITLES.contains(&title.to_lowercase().as_str()) {
        String::new()
    } else {
        title
    }
}

/// What follows a step's number: "Read the tokens" in "1. Read the tokens" and in
/// "Step 1: Read the tokens". `None` for text that is not numbered.
fn numbered(text: &str) -> Option<&str> {
    let after_word = STEP_WORDS.iter().find_map(|word| {
        let (start, rest) = text.split_at_checked(word.len())?;
        start.eq_ignore_ascii_case(word).then_some(rest)
    });
    let counted = after_word.unwrap_or(text);
    let rest = counted.trim_start_matches(|c: char| c.is_ascii_digit());
    if rest.len() == counted.len() {
        return None;
    }
    // A dash after a bare number may be a range or a minus.
    let rest = if after_word.is_some() {
        rest.trim_start()
            .strip_prefix(['.', ')', ':', '-', '–', '—'])
    } else {
        rest.strip_prefix(['.', ')', ':'])
    }?;
    // "2.1 Colours" and "1.5 px" are no numbers of a step.
    rest.starts_with(' ').then(|| rest.trim())
}

/// The words of a step: those in bold when it opens with some, as Claude puts a step's
/// name ahead of its details, else its whole line.
fn label(item: &str) -> String {
    let item = numbered(item).unwrap_or(item).trim();
    let lead = item
        .strip_prefix("**")
        .and_then(|rest| rest.split_once("**"))
        .map(|(lead, _)| lead)
        .filter(|lead| !lead.trim().is_empty());
    let label = plain(lead.unwrap_or(item));
    label.trim_end_matches([':', '.']).to_owned()
}

/// `text` without its marks for bold and code, and with links as their words.
fn plain(text: &str) -> String {
    let mut plain = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(open) = rest.find('[') {
        let link = rest[open + 1..]
            .split_once("](")
            .and_then(|(words, after)| {
                let (_, after) = after.split_once(')')?;
                (!words.contains(['[', ']'])).then_some((words, after))
            });
        let (words, after) = link.unwrap_or(("[", &rest[open + 1..]));
        plain.push_str(&rest[..open]);
        plain.push_str(words);
        rest = after;
    }
    plain.push_str(rest);
    plain.replace("**", "").replace('`', "").trim().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn steps(text: &str) -> Vec<String> {
        let plan = Plan::parse(text);
        plan.steps.into_iter().map(|step| step.label).collect()
    }

    #[test]
    fn a_numbered_list_is_the_steps() {
        let text = "# Plan: Add dark mode\n\nThe app has one light theme.\n\n\
            1. **Read the colour tokens**: see `theme.css`\n   - 3 files\n   1. nested\n\
            2. Add a theme switch to [Settings](src/settings.rs)\n\
            ```sh\n3. not a step\n```\n\
            3) Save the `choice` in config[theme].\n";
        let plan = Plan::parse(text);
        assert_eq!(plan.title, "Add dark mode");
        assert_eq!(
            steps(text),
            [
                "Read the colour tokens",
                "Add a theme switch to Settings",
                "Save the choice in config[theme]"
            ]
        );
        assert_eq!(plan.text, text.trim());
    }

    #[test]
    fn numbered_headings_come_before_the_lists_under_them() {
        let text = "## Refactor sign-in\n### Step 1: Extract the form\n1. move it\n2. test it\n\
            ### Step 2 — Drop the old page\n- delete it\n## Verification\n1. run it\n2. look\n";
        assert_eq!(Plan::parse(text).title, "Refactor sign-in");
        assert_eq!(steps(text), ["Extract the form", "Drop the old page"]);
        assert_eq!(
            steps("## 1. One\n## 2. Two\n### 2.1 Part\n"),
            ["One", "Two"]
        );
    }

    #[test]
    fn bullets_count_only_under_a_heading_for_steps() {
        let text = "# Context\n- it is slow\n- it is old\n## Changes\n### src/a.rs\n\
            - **Cache** the rows\n### src/b.rs\n- Drop the copy\n## Verification\n- run the tests\n";
        assert_eq!(Plan::parse(text).title, "", "every plan has a context");
        assert_eq!(steps(text), ["Cache", "Drop the copy"]);
        // The checks at the end are no steps while the steps are known.
        let text = "## Steps\n1. One\n2. Two\n\n## Verification\n1. Look\n2. Listen\n";
        assert_eq!(steps(text), ["One", "Two"]);
    }

    #[test]
    fn a_plan_that_is_no_list_is_shown_whole() {
        for text in [
            "",
            "Move the colours into tokens, then add a switch.",
            "1. Only this",
            "# Notes\n- it is slow\n- it is old",
            "3 files change\n2.1 px wide\n4.5 px high",
        ] {
            assert!(steps(text).is_empty(), "{text:?}");
        }
    }

    #[test]
    fn a_step_taken_out_sends_the_plan_back() {
        let mut plan = Plan::parse("1. One\n2. Two\n3. Three\n4. Four");
        assert_eq!(plan.answer_label(), "Approve");
        assert_eq!(plan.answer(), Decision::Allow);
        plan.toggle(3);
        assert_eq!(plan.answer_label(), "Send back without step 4");
        let steps = vec!["Four".to_owned()];
        assert_eq!(plan.answer(), Decision::WithoutSteps { steps });
        plan.toggle(1);
        assert_eq!(plan.answer_label(), "Send back without steps 2 and 4");
        plan.toggle(0);
        assert_eq!(plan.answer_label(), "Send back without 3 steps");
        for step in [0, 1, 3, 9] {
            plan.toggle(step);
        }
        assert_eq!(plan.answer(), Decision::Allow, "all put back");
    }
}
