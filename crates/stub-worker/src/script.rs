//! `STUB_SCRIPT`: what each session and judge call does, per unit and
//! attempt.
//!
//! The script is `;`-separated rules, `<slug>:<U-###>#<n|*>=<actions>` or
//! `judge:<slug>#<n|*>=<actions>`, the actions `+`-separated. A `;` or `+`
//! splits only where a rule or an action starts after it, so a shell
//! command or a verdict may hold either. A rule for the attempt itself wins
//! over a `*` rule.

/// One thing a scripted session does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// Copy every reference file the unit's `owns` match.
    Copy,
    /// Copy, then put the defect of that kind in place of the reference file.
    Defect(String),
    /// Also write these paths.
    Outside(Vec<String>),
    /// Run it through the shell tool, logged as a tool call.
    Shell(String),
    /// Run it silently, no tool call logged.
    Exec(String),
    Question(String),
    Environment(String),
    /// The whole stream, but no report line.
    Silent,
    /// Exit 1 with `stub: crashed` on stderr.
    Crash,
    /// Sleep this many milliseconds first.
    Sleep(u64),
    /// Report done, change nothing.
    Noop,
    /// The judge's verdict: JSON, or `@<file>` holding it.
    Verdict(String),
    /// The judge answers prose with no JSON.
    Unreadable,
}

/// The action names, as they start an action.
const NAMES: [&str; 13] = [
    "copy",
    "defect:",
    "outside:",
    "shell:",
    "exec:",
    "question:",
    "environment:",
    "silent",
    "crash",
    "sleep:",
    "noop",
    "verdict:",
    "unreadable",
];

impl Action {
    /// The action's name, without its argument.
    pub fn name(&self) -> &'static str {
        match self {
            Action::Copy => "copy",
            Action::Defect(_) => "defect",
            Action::Outside(_) => "outside",
            Action::Shell(_) => "shell",
            Action::Exec(_) => "exec",
            Action::Question(_) => "question",
            Action::Environment(_) => "environment",
            Action::Silent => "silent",
            Action::Crash => "crash",
            Action::Sleep(_) => "sleep",
            Action::Noop => "noop",
            Action::Verdict(_) => "verdict",
            Action::Unreadable => "unreadable",
        }
    }

    fn parse(text: &str) -> Result<Action, String> {
        let arg = |name: &str| text.strip_prefix(name).map(str::to_string);
        let action = match text {
            "copy" => Action::Copy,
            "silent" => Action::Silent,
            "crash" => Action::Crash,
            "noop" => Action::Noop,
            "unreadable" => Action::Unreadable,
            _ => {
                if let Some(kind) = arg("defect:") {
                    Action::Defect(kind)
                } else if let Some(paths) = arg("outside:") {
                    Action::Outside(paths.split(',').map(|p| p.trim().to_string()).collect())
                } else if let Some(c) = arg("shell:") {
                    Action::Shell(c)
                } else if let Some(c) = arg("exec:") {
                    Action::Exec(c)
                } else if let Some(q) = arg("question:") {
                    Action::Question(q)
                } else if let Some(e) = arg("environment:") {
                    Action::Environment(e)
                } else if let Some(ms) = arg("sleep:") {
                    Action::Sleep(ms.parse().map_err(|_| format!("bad sleep `{ms}`"))?)
                } else if let Some(v) = arg("verdict:") {
                    Action::Verdict(v)
                } else {
                    return Err(format!("unknown action `{text}`"));
                }
            }
        };
        Ok(action)
    }
}

/// Whom a rule is for: `calc:U-004` or `judge:calc`.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Rule {
    subject: String,
    /// `None` for `*`.
    attempt: Option<u32>,
    actions: String,
}

/// Reads `<subject>#<n|*>=` off the start of `text`.
fn rule_head(text: &str) -> Option<(String, Option<u32>, &str)> {
    let (head, rest) = text.split_once('=')?;
    let (subject, n) = head.trim().split_once('#')?;
    let (left, right) = subject.split_once(':')?;
    let word = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
    if !word(left) || !word(right) {
        return None;
    }
    let attempt = match n {
        "*" => None,
        n => Some(n.parse().ok()?),
    };
    Some((subject.to_string(), attempt, rest))
}

/// Splits `text` at each `sep` after which `starts` holds.
fn split_where(text: &str, sep: char, starts: impl Fn(&str) -> bool) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut from = 0;
    for (i, _) in text.match_indices(sep) {
        if starts(&text[i + 1..]) {
            parts.push(&text[from..i]);
            from = i + 1;
        }
    }
    parts.push(&text[from..]);
    parts
}

fn parse_rules(script: &str) -> Vec<Rule> {
    split_where(script, ';', |rest| rule_head(rest.trim_start()).is_some())
        .into_iter()
        .filter_map(|r| rule_head(r.trim()))
        .map(|(subject, attempt, actions)| Rule {
            subject,
            attempt,
            actions: actions.to_string(),
        })
        .collect()
}

/// The actions the script gives `subject` (`calc:U-004`, `judge:calc`) at
/// attempt `n`; `None` when no rule applies.
pub fn actions_for(script: &str, subject: &str, n: u32) -> Option<Result<Vec<Action>, String>> {
    let rules = parse_rules(script);
    let rule = rules
        .iter()
        .find(|r| r.subject == subject && r.attempt == Some(n))
        .or_else(|| {
            rules
                .iter()
                .find(|r| r.subject == subject && r.attempt.is_none())
        })?;
    let actions = split_where(&rule.actions, '+', |rest| {
        NAMES.iter().any(|n| rest.starts_with(n))
    })
    .into_iter()
    .map(|a| Action::parse(a.trim()))
    .collect();
    Some(actions)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_attempt_wins_over_the_star_rule() {
        let s = "calc:U-004#*=copy;calc:U-004#2=defect:row+shell:ls -l;judge:calc#1=unreadable";
        assert_eq!(
            actions_for(s, "calc:U-004", 1),
            Some(Ok(vec![Action::Copy]))
        );
        assert_eq!(
            actions_for(s, "calc:U-004", 2),
            Some(Ok(vec![
                Action::Defect("row".into()),
                Action::Shell("ls -l".into())
            ]))
        );
        assert_eq!(
            actions_for(s, "judge:calc", 1),
            Some(Ok(vec![Action::Unreadable]))
        );
        assert_eq!(actions_for(s, "judge:calc", 2), None);
        assert_eq!(actions_for(s, "calc:U-005", 1), None);
    }

    #[test]
    fn separators_inside_commands_and_verdicts_stay() {
        let s = r#"calc:U-001#1=copy+exec:a=1; echo $((1+2));judge:calc#*=verdict:{"actions":[],"environment":"a+b; c"}"#;
        assert_eq!(
            actions_for(s, "calc:U-001", 1),
            Some(Ok(vec![
                Action::Copy,
                Action::Exec("a=1; echo $((1+2))".into())
            ]))
        );
        assert_eq!(
            actions_for(s, "judge:calc", 3),
            Some(Ok(vec![Action::Verdict(
                r#"{"actions":[],"environment":"a+b; c"}"#.into()
            )]))
        );
    }

    #[test]
    fn an_unknown_action_is_an_error() {
        assert!(matches!(
            actions_for("calc:U-001#1=cpy", "calc:U-001", 1),
            Some(Err(_))
        ));
    }
}
