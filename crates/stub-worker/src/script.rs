//! `STUB_SCRIPT`: what each session does, per subject and attempt.
//!
//! The script is `;`-separated rules, `<slug>:<U-###>#<n|*>=<actions>` for
//! a unit's sessions or `<slug>:repair#<n|*>=<actions>` for the repairs of
//! an SDD's whole failure, the actions `+`-separated. A `;` or `+` splits
//! only where a rule or an action starts after it, so a shell command may
//! hold either. A rule for the attempt itself wins over a `*` rule.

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
    /// Ask this question; several make one report with every question.
    Question(String),
    Environment(String),
    /// Report `blocked` because the fix lies elsewhere.
    Elsewhere(String),
    /// Report this problem, with any outcome.
    Problem(String),
    /// Report this decision.
    Decide(String),
    /// After the steps so far, sleep this many milliseconds with no output.
    Stall(u64),
    /// After the steps so far, sleep this many milliseconds writing a
    /// stream line every 200 ms.
    Beat(u64),
    /// End the stream on a rate-limit error, after the steps so far.
    RateLimit,
    /// Run `vitrify check <args>` through the shell tool.
    Check(String),
    /// Run `vitrify note '<text>'` through the shell tool.
    Note(String),
    /// The whole stream, but no report line.
    Silent,
    /// Exit 1 with `stub: crashed` on stderr.
    Crash,
    /// Sleep this many milliseconds first.
    Sleep(u64),
    /// Report done, change nothing.
    Noop,
}

/// The action names, as they start an action.
const NAMES: [&str; 19] = [
    "check:",
    "note:",
    "copy",
    "defect:",
    "outside:",
    "shell:",
    "exec:",
    "question:",
    "environment:",
    "elsewhere:",
    "problem:",
    "decide:",
    "stall:",
    "beat:",
    "ratelimit",
    "silent",
    "crash",
    "sleep:",
    "noop",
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
            Action::Elsewhere(_) => "elsewhere",
            Action::Problem(_) => "problem",
            Action::Decide(_) => "decide",
            Action::Stall(_) => "stall",
            Action::Beat(_) => "beat",
            Action::RateLimit => "ratelimit",
            Action::Check(_) => "check",
            Action::Note(_) => "note",
            Action::Silent => "silent",
            Action::Crash => "crash",
            Action::Sleep(_) => "sleep",
            Action::Noop => "noop",
        }
    }

    fn parse(text: &str) -> Result<Action, String> {
        let arg = |name: &str| text.strip_prefix(name).map(str::to_string);
        let action = match text {
            "copy" => Action::Copy,
            "silent" => Action::Silent,
            "crash" => Action::Crash,
            "noop" => Action::Noop,
            "ratelimit" => Action::RateLimit,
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
                } else if let Some(a) = arg("check:") {
                    Action::Check(a)
                } else if let Some(t) = arg("note:") {
                    Action::Note(t)
                } else if let Some(e) = arg("elsewhere:") {
                    Action::Elsewhere(e)
                } else if let Some(p) = arg("problem:") {
                    Action::Problem(p)
                } else if let Some(d) = arg("decide:") {
                    Action::Decide(d)
                } else if let Some(ms) = arg("stall:") {
                    Action::Stall(ms.parse().map_err(|_| format!("bad stall `{ms}`"))?)
                } else if let Some(ms) = arg("beat:") {
                    Action::Beat(ms.parse().map_err(|_| format!("bad beat `{ms}`"))?)
                } else if let Some(ms) = arg("sleep:") {
                    Action::Sleep(ms.parse().map_err(|_| format!("bad sleep `{ms}`"))?)
                } else {
                    return Err(format!("unknown action `{text}`"));
                }
            }
        };
        Ok(action)
    }
}

/// Whom a rule is for: `calc:U-004` or `calc:repair`.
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

/// The actions the script gives `subject` (`calc:U-004`, `calc:repair`) at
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
        let s = "calc:U-004#*=copy;calc:U-004#2=defect:row+shell:ls -l;calc:repair#1=noop";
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
            actions_for(s, "calc:repair", 1),
            Some(Ok(vec![Action::Noop]))
        );
        assert_eq!(actions_for(s, "calc:repair", 2), None);
        assert_eq!(actions_for(s, "calc:U-005", 1), None);
    }

    #[test]
    fn separators_inside_commands_stay() {
        let s = r#"calc:U-001#1=copy+exec:a=1; echo $((1+2));calc:repair#*=question:a+b; c"#;
        assert_eq!(
            actions_for(s, "calc:U-001", 1),
            Some(Ok(vec![
                Action::Copy,
                Action::Exec("a=1; echo $((1+2))".into())
            ]))
        );
        assert_eq!(
            actions_for(s, "calc:repair", 3),
            Some(Ok(vec![Action::Question("a+b; c".into())]))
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
