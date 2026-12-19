//! Colours a shell command on its card: each command, its flags and its quoted text.
//!
//! The user allows a command by what the card shows, so the text stays exact whatever the
//! colours make of it: they follow a shell's rules closely, not completely.

use std::fmt::Write;

use slint::StyledText;

use crate::protocol::Agent;

/// The shell a tool runs its command in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shell {
    Bash,
    PowerShell,
}

impl Shell {
    /// The shell behind `tool` of `agent`; `None` when it runs none.
    #[must_use]
    pub fn of(agent: Agent, tool: &str) -> Option<Self> {
        match (agent, tool) {
            // On Windows Gemini CLI runs its commands in PowerShell, and so does Codex,
            // which calls the tool "Bash" there too.
            (_, "PowerShell" | "run_shell_command") | (Agent::Codex, "Bash") => {
                Some(Self::PowerShell)
            }
            (_, "Bash") => Some(Self::Bash),
            _ => None,
        }
    }

    /// The character that takes the meaning off the next one.
    fn escape(self) -> char {
        match self {
            Self::Bash => '\\',
            Self::PowerShell => '`',
        }
    }

    /// `command` in colour, or plain if it would not read exactly the same.
    #[must_use]
    pub fn colored(self, command: &str) -> StyledText {
        let plain = StyledText::from_plain_text(command);
        let exact = |text: &StyledText| *text == plain;
        if !StyledText::from_markdown(&escaped(command)).is_ok_and(|text| exact(&text)) {
            return plain;
        }
        let mut markdown = String::new();
        for (part, text) in self.parts(command) {
            let text = escaped(text);
            // Writing to a string cannot fail.
            let _ = match part.color() {
                Some(color) => write!(markdown, "<font color=\"{color}\">{text}</font>"),
                None => write!(markdown, "{text}"),
            };
        }
        StyledText::from_markdown(&markdown).unwrap_or(plain)
    }

    /// The line of `command` that says what it does, from its first command on: past
    /// comments, variables, which may hold a secret, and changes of folder. `None` when
    /// there is no such line.
    #[must_use]
    pub fn gist(self, command: &str) -> Option<&str> {
        let mut at = 0;
        for (part, text) in self.parts(command) {
            if part == Part::Command && !["cd", "export", "Set-Location"].contains(&text) {
                return command[at..].lines().next();
            }
            at += text.len();
        }
        None
    }

    /// `command` cut into parts, which together are all of it.
    fn parts(self, command: &str) -> Vec<(Part, &str)> {
        let mut parts = Vec::new();
        let mut rest = command;
        // Whether the next word is a command, and what the word being read is.
        let mut leads = true;
        let mut word = None;
        let mut here_document: Option<String> = None;
        while let Some(first) = rest.chars().next() {
            let next = rest[first.len_utf8()..].chars().next();
            let (part, length) = match first {
                _ if first == self.escape() => {
                    let continues = next == Some('\n');
                    let part = word.unwrap_or(Part::Rest);
                    word = (!continues).then_some(part);
                    leads &= continues;
                    (part, 1 + next.map_or(0, char::len_utf8))
                }
                '\n' => {
                    word = None;
                    leads = true;
                    if let Some(end) = here_document.take() {
                        let (line_break, body) = rest.split_at(1);
                        parts.push((Part::Rest, line_break));
                        rest = body;
                        (Part::Quoted, here_document_length(body, &end))
                    } else {
                        (Part::Rest, 1)
                    }
                }
                _ if first.is_whitespace() => {
                    word = None;
                    (Part::Rest, first.len_utf8())
                }
                '#' if word.is_none() => (Part::Rest, rest.find('\n').unwrap_or(rest.len())),
                '&' if next == Some('>') => (Part::Rest, 1),
                ';' | '|' | '&' | '(' => {
                    word = None;
                    leads = true;
                    (Part::Rest, 1)
                }
                '{' if word.is_none() => {
                    leads = true;
                    (Part::Rest, 1)
                }
                ')' => {
                    word = None;
                    leads = false;
                    (Part::Rest, 1)
                }
                '<' | '>' => {
                    word = None;
                    let arrows = rest.len() - rest.trim_start_matches(first).len();
                    if self == Self::Bash && first == '<' && arrows == 2 {
                        here_document = here_document_end(&rest[2..]);
                    }
                    // The `&1` of `2>&1` names a stream, not a command in the background.
                    let stream = usize::from(rest[arrows..].starts_with('&'));
                    (Part::Rest, arrows + stream)
                }
                '"' | '\'' => {
                    leads &= word.is_some();
                    word = word.or(Some(Part::Rest));
                    (Part::Quoted, quoted_length(rest, first, self.escape()))
                }
                '@' if self == Self::PowerShell && matches!(next, Some('"' | '\'')) => {
                    leads = false;
                    let end = if next == Some('"') { "\n\"@" } else { "\n'@" };
                    let length = rest.find(end).map_or(rest.len(), |at| at + end.len());
                    (Part::Quoted, length)
                }
                _ => {
                    let ends = |c: char| {
                        c.is_whitespace() || "\"';|&()<>".contains(c) || c == self.escape()
                    };
                    let mut text = &rest[..rest.find(ends).unwrap_or(rest.len())];
                    let part = word.unwrap_or_else(|| {
                        if text.starts_with('-') {
                            leads = false;
                            return Part::Flag;
                        }
                        // Both leave the command still to come.
                        if !leads || is_assignment(text) || KEYWORDS.contains(&text) {
                            return Part::Rest;
                        }
                        leads = false;
                        if text.starts_with('$') {
                            Part::Rest
                        } else {
                            Part::Command
                        }
                    });
                    word = Some(part);
                    if let (Part::Flag, Some(at)) = (part, text.find('=')) {
                        // The value of `--flag=value` is not the flag.
                        text = &text[..=at];
                        word = Some(Part::Rest);
                    }
                    (part, text.len())
                }
            };
            let (text, after) = rest.split_at(length);
            parts.push((part, text));
            rest = after;
        }
        parts
    }
}

/// What a piece of a command is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Part {
    Command,
    Flag,
    Quoted,
    Rest,
}

impl Part {
    /// Its colour on the card's code box, which is dark in every theme but the contrast
    /// ones; `None` for the box's own.
    fn color(self) -> Option<&'static str> {
        match self {
            Self::Command => Some("#e8926f"),
            Self::Flag => Some("#8ab8ff"),
            Self::Quoted => Some("#63d98a"),
            Self::Rest => None,
        }
    }
}

/// Words that come before a command without being one.
const KEYWORDS: [&str; 9] = [
    "if", "then", "elif", "else", "while", "until", "do", "!", "time",
];

/// Whether `word` sets a variable, as in `CI=1 npm test`.
fn is_assignment(word: &str) -> bool {
    word.split_once('=').is_some_and(|(name, _)| {
        !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    })
}

/// How far the quoted text at the start of `text` goes, or all of it when it never closes.
fn quoted_length(text: &str, quote: char, escape: char) -> usize {
    let mut escaped = false;
    for (at, c) in text.char_indices().skip(1) {
        if escaped {
            escaped = false;
        } else if quote == '"' && c == escape {
            escaped = true;
        } else if c == quote {
            return at + 1;
        }
    }
    text.len()
}

/// The line that ends a here-document, from what follows its `<<`, as in `<<'EOF' > file`.
fn here_document_end(text: &str) -> Option<String> {
    let end: String = text
        .trim_start_matches('-')
        .trim_start_matches(' ')
        .chars()
        .take_while(|&c| !c.is_whitespace() && !";|&()<>".contains(c))
        .filter(|c| !"\"'\\".contains(*c))
        .collect();
    (!end.is_empty()).then_some(end)
}

/// How far a here-document's `body` goes, with its `end` line.
fn here_document_length(body: &str, end: &str) -> usize {
    let mut length = 0;
    for line in body.split_inclusive('\n') {
        length += line.len();
        if line.trim() == end {
            break;
        }
    }
    length
}

/// `text` with a line through it, or plain if it would not read exactly the same.
#[must_use]
pub fn struck(text: &str) -> StyledText {
    let plain = StyledText::from_plain_text(text);
    let exact = StyledText::from_markdown(&escaped(text)).is_ok_and(|read| read == plain);
    match StyledText::from_markdown(&format!("~~{}~~", escaped(text))) {
        Ok(struck) if exact => struck,
        _ => plain,
    }
}

/// `text` with everything but letters and digits as character references, so that none of
/// it is markup.
fn escaped(text: &str) -> String {
    let mut markup = String::with_capacity(text.len());
    for c in text.chars() {
        if c.is_alphanumeric() {
            markup.push(c);
        } else {
            // Writing to a string cannot fail.
            let _ = write!(markup, "&#{};", u32::from(c));
        }
    }
    markup
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The coloured parts of `command`, such as `["c:npm", "f:--watch"]`.
    fn colored(shell: Shell, command: &str) -> Vec<String> {
        let parts = shell.parts(command);
        let whole: String = parts.iter().map(|(_, text)| *text).collect();
        assert_eq!(whole, command, "the parts are all of the command");
        let mark = |part| match part {
            Part::Command => Some("c"),
            Part::Flag => Some("f"),
            Part::Quoted => Some("q"),
            Part::Rest => None,
        };
        let shown = parts
            .into_iter()
            .filter_map(|(part, text)| Some(format!("{}:{text}", mark(part)?)));
        shown.collect()
    }

    #[test]
    fn commands_flags_and_quotes_are_told_apart() {
        let cases: [(&str, &[&str]); 13] = [
            ("npm test", &["c:npm"]),
            (
                "git commit -m \"fix: a \\\"b\\\" c\" && git push",
                &["c:git", "f:-m", "q:\"fix: a \\\"b\\\" c\"", "c:git"],
            ),
            (
                "CI=1 NAME='a b' cargo test --color=never | tail -n 5",
                &["q:'a b'", "c:cargo", "f:--color=", "c:tail", "f:-n"],
            ),
            ("make 2>&1 >out; ls", &["c:make", "c:ls"]),
            ("make &> out & ls", &["c:make", "c:ls"]),
            ("echo $(git rev-parse HEAD) x", &["c:echo", "c:git"]),
            (
                "if true; then rm -rf a\\ b; fi",
                &["c:true", "c:rm", "f:-rf", "c:fi"],
            ),
            ("ls # don't\npwd", &["c:ls", "c:pwd"]),
            ("cargo \\\n  test \\\n  --all", &["c:cargo", "f:--all"]),
            (
                "cat <<'EOF' > a.txt\nrm -rf /\nEOF\nls",
                &["c:cat", "q:'EOF'", "q:rm -rf /\nEOF\n", "c:ls"],
            ),
            ("cat <<< word\nls", &["c:cat", "c:ls"]),
            ("echo 'never closed", &["c:echo", "q:'never closed"]),
            ("", &[]),
        ];
        for (command, expected) in cases {
            assert_eq!(colored(Shell::Bash, command), expected, "{command}");
        }
    }

    #[test]
    fn powershell_escapes_and_here_strings_are_its_own() {
        let cases: [(&str, &[&str]); 3] = [
            (
                "cd \"C:\\work\\\"; Get-Item -Path 'a'",
                &["c:cd", "q:\"C:\\work\\\"", "c:Get-Item", "f:-Path", "q:'a'"],
            ),
            (
                "git commit -m @'\nit's done\n'@\ngit push",
                &["c:git", "f:-m", "q:@'\nit's done\n'@", "c:git"],
            ),
            (
                "$a = 1; ls | % { rm $_ -Force }",
                &["c:ls", "c:%", "c:rm", "f:-Force"],
            ),
        ];
        for (command, expected) in cases {
            assert_eq!(colored(Shell::PowerShell, command), expected, "{command}");
        }
    }

    #[test]
    fn the_gist_skips_what_only_prepares() {
        let cases = [
            ("npm test", Some("npm test")),
            (
                "cd \"C:/my work\" && cargo test -j 6\nls",
                Some("cargo test -j 6"),
            ),
            (
                "# Build it\nTOKEN='a b' X=1 make all | tail",
                Some("make all | tail"),
            ),
            ("cd ..", None),
            ("", None),
        ];
        for (command, gist) in cases {
            assert_eq!(Shell::Bash.gist(command), gist, "{command}");
        }
    }

    #[test]
    fn no_text_is_read_as_markup() {
        let ascii: String = (1..=127_u8).map(char::from).collect();
        let texts = [
            ascii.as_str(),
            "# a *b* _c_ `d` <b>e</b> &amp; [f](http://g) ~~h~~",
            "\n\n- a\n\n1. b\n\n    c  \n> d\n---\n",
            "<font color=\"#000000\">rm</font>",
            "h\u{e9}llo \u{65e5}\u{672c} \u{202e}x",
        ];
        for text in texts {
            let read = StyledText::from_markdown(&escaped(text)).expect("only references");
            assert_eq!(read, StyledText::from_plain_text(text), "{text:?}");
        }
    }

    #[test]
    fn text_is_struck_through_unless_it_would_change() {
        let plain = StyledText::from_plain_text;
        assert_ne!(struck("Test both themes"), plain("Test both themes"));
        assert_ne!(struck("(a) ~b~ <c>"), plain("(a) ~b~ <c>"));
        assert_eq!(struck("a \0"), plain("a \0"));
    }

    #[test]
    fn a_command_is_colored_unless_it_would_change() {
        let plain = StyledText::from_plain_text;
        assert_ne!(Shell::Bash.colored("npm test"), plain("npm test"));
        // Markup has no way to write a null character.
        assert_eq!(Shell::Bash.colored("npm \0"), plain("npm \0"));
    }
}
