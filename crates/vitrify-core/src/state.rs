//! `state.json`: what vitrify records per SDD.
//!
//! ```json
//! {
//!   "format": 3,
//!   "test": {
//!     "key": "77aa01f3b9c2",
//!     "run": "run-20261127T101500Z-p4242",
//!     "seconds": 512
//!   },
//!   "units": {
//!     "U-004": {
//!       "code": "a1b2c3d4e5f6",
//!       "trace": {
//!         "C-001": "77de10…",
//!         "sdd.md": "3f1c9e…",
//!         "unit": "9a0b44…"
//!       }
//!     }
//!   }
//! }
//! ```
//!
//! - `units.<id>.trace`: the files the unit's code was generated from, as
//!   full git blob ids, keyed as [`crate::hash::trace`] describes.
//! - `units.<id>.code`: the unit's code hash when its SDD last passed.
//! - `units.<id>.blocked`: an open question a session raised.
//! - `test`: the SDD's test key at its last passing test pass, the run that
//!   recorded it, and how long the pass took in whole seconds.
//!
//! [`State::to_json`] writes sorted keys, two-space indents and a final
//! newline, so the same state is always the same bytes. A key that is not
//! part of the format is refused on parse.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// A trace: trace key → git blob id.
pub type Trace = BTreeMap<String, String>;

/// The format number this crate reads and writes.
pub const FORMAT: u32 = 3;

/// The test record of an SDD's last passing test pass.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TestRecord {
    /// The test key the pass ran at.
    pub key: String,
    /// The run's job id.
    pub run: String,
    /// The pass's wall clock, in whole seconds.
    pub seconds: u64,
}

/// What is recorded for one unit. Fields are in key order.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UnitRecord {
    /// An open question a session raised.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blocked: Option<String>,
    /// The code hash when the SDD last passed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    /// The trace the code was generated from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trace: Option<Trace>,
}

impl UnitRecord {
    fn is_empty(&self) -> bool {
        self.blocked.is_none() && self.code.is_none() && self.trace.is_none()
    }
}

/// A parsed `state.json`. Fields are in key order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct State {
    /// Always [`FORMAT`].
    pub format: u32,
    /// The last passing test pass.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub test: Option<TestRecord>,
    /// Per unit, by id.
    #[serde(default)]
    pub units: BTreeMap<String, UnitRecord>,
}

impl Default for State {
    fn default() -> State {
        State {
            format: FORMAT,
            test: None,
            units: BTreeMap::new(),
        }
    }
}

/// Why a `state.json` was refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{message}")]
pub struct StateError {
    /// The 1-based line, when the JSON parser knows it.
    pub line: Option<usize>,
    /// What is wrong.
    pub message: String,
}

fn hex(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn short_hash(s: &str) -> bool {
    s.len() == 12 && hex(s)
}

impl State {
    /// Parses and checks a `state.json` text.
    pub fn parse(text: &str) -> Result<State, StateError> {
        let st: State = serde_json::from_str(text).map_err(|e| StateError {
            line: (e.line() > 0).then_some(e.line()),
            message: e.to_string(),
        })?;
        let bad = |message: String| {
            Err(StateError {
                line: None,
                message,
            })
        };
        if st.format != FORMAT {
            return bad(format!("format {} is not {FORMAT}", st.format));
        }
        if let Some(t) = &st.test
            && !short_hash(&t.key)
        {
            return bad(format!(
                "test.key `{}` is not 12 lowercase hex characters",
                t.key
            ));
        }
        for (id, u) in &st.units {
            if !crate::spec::is_id(id, "U") {
                return bad(format!("units: `{id}` is not U-###"));
            }
            if let Some(c) = &u.code
                && !short_hash(c)
            {
                return bad(format!(
                    "units.{id}.code `{c}` is not 12 lowercase hex characters"
                ));
            }
            if let Some(q) = &u.blocked
                && !crate::spec::is_id(q, "Q")
            {
                return bad(format!("units.{id}.blocked `{q}` is not Q-###"));
            }
            for (k, oid) in u.trace.iter().flatten() {
                if !hex(oid) {
                    return bad(format!(
                        "units.{id}.trace.{k} `{oid}` is not a lowercase hex object id"
                    ));
                }
            }
        }
        Ok(st)
    }

    /// The canonical bytes: sorted keys, two-space indents, final newline.
    pub fn to_json(&self) -> String {
        let mut s = serde_json::to_string_pretty(self).unwrap_or_default();
        s.push('\n');
        s
    }

    /// The record of a unit.
    pub fn unit(&self, id: &str) -> Option<&UnitRecord> {
        self.units.get(id)
    }

    fn edit(&mut self, id: &str, f: impl FnOnce(&mut UnitRecord)) {
        let r = self.units.entry(id.to_string()).or_default();
        f(r);
        if r.is_empty() {
            self.units.remove(id);
        }
    }

    /// Records the trace a unit's code was generated from.
    pub fn set_trace(&mut self, id: &str, trace: Trace) {
        self.edit(id, |r| r.trace = Some(trace));
    }

    /// Records a unit's code hash.
    pub fn set_code(&mut self, id: &str, code: impl Into<String>) {
        let code = code.into();
        self.edit(id, |r| r.code = Some(code));
    }

    /// Records the test record of a passing test pass.
    pub fn set_test(&mut self, record: TestRecord) {
        self.test = Some(record);
    }

    /// Records the question a unit is blocked on, or clears it with `None`.
    pub fn set_blocked(&mut self, id: &str, question: Option<String>) {
        self.edit(id, |r| r.blocked = question);
    }

    /// Drops the records of units not in `ids`.
    pub fn retain_units<'a>(&mut self, ids: impl IntoIterator<Item = &'a str>) {
        let keep: std::collections::BTreeSet<&str> = ids.into_iter().collect();
        self.units.retain(|id, _| keep.contains(id.as_str()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> State {
        let mut s = State::default();
        s.set_test(TestRecord {
            key: "77aa01f3b9c2".into(),
            run: "run-20261127T101500Z-p4242".into(),
            seconds: 512,
        });
        let trace: Trace = [
            ("unit", "9a0b44"),
            ("sdd.md", "3f1c9e"),
            ("payments:C-004", "c41a7b"),
            ("C-001", "77de10"),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
        s.set_trace("U-004", trace.clone());
        s.set_code("U-004", "a1b2c3d4e5f6");
        s.set_trace("U-006", trace);
        s.set_blocked("U-006", Some("Q-004".into()));
        s
    }

    #[test]
    fn writes_canonical_bytes() {
        let text = sample().to_json();
        assert_eq!(
            text,
            r#"{
  "format": 3,
  "test": {
    "key": "77aa01f3b9c2",
    "run": "run-20261127T101500Z-p4242",
    "seconds": 512
  },
  "units": {
    "U-004": {
      "code": "a1b2c3d4e5f6",
      "trace": {
        "C-001": "77de10",
        "payments:C-004": "c41a7b",
        "sdd.md": "3f1c9e",
        "unit": "9a0b44"
      }
    },
    "U-006": {
      "blocked": "Q-004",
      "trace": {
        "C-001": "77de10",
        "payments:C-004": "c41a7b",
        "sdd.md": "3f1c9e",
        "unit": "9a0b44"
      }
    }
  }
}
"#
        );
        assert_eq!(State::parse(&text), Ok(sample()));
        assert_eq!(
            State::default().to_json(),
            "{\n  \"format\": 3,\n  \"units\": {}\n}\n"
        );
    }

    #[test]
    fn helpers_edit_and_drop_records() {
        let mut s = sample();
        s.set_blocked("U-006", None);
        assert!(s.unit("U-006").is_some_and(|u| u.blocked.is_none()));
        s.set_blocked("U-009", Some("Q-001".into()));
        s.set_blocked("U-009", None);
        assert!(s.unit("U-009").is_none());
        s.retain_units(["U-004"]);
        assert_eq!(s.units.keys().collect::<Vec<_>>(), vec!["U-004"]);
    }

    #[test]
    fn refuses_bad_shapes_clearly() {
        let cases = [
            ("{", "EOF while parsing"),
            ("{\"format\": 2}", "format 2 is not 3"),
            ("{\"format\": 3, \"extra\": 1}", "unknown field `extra`"),
            (
                "{\"format\": 3, \"test\": {\"key\": \"XYZ\", \"run\": \"r\", \"seconds\": 1}}",
                "test.key `XYZ`",
            ),
            (
                "{\"format\": 3, \"units\": {\"U-1\": {}}}",
                "`U-1` is not U-###",
            ),
            (
                "{\"format\": 3, \"units\": {\"U-001\": {\"code\": \"abc\"}}}",
                "units.U-001.code",
            ),
            (
                "{\"format\": 3, \"units\": {\"U-001\": {\"blocked\": \"x\"}}}",
                "units.U-001.blocked",
            ),
            (
                "{\"format\": 3, \"units\": {\"U-001\": {\"trace\": {\"unit\": \"ZZ\"}}}}",
                "units.U-001.trace.unit",
            ),
            (
                "{\"format\": 3, \"units\": {\"U-001\": {\"status\": \"Built\"}}}",
                "unknown field `status`",
            ),
        ];
        for (text, want) in cases {
            let e = State::parse(text).unwrap_err();
            assert!(e.message.contains(want), "{text}: {}", e.message);
        }
        assert_eq!(
            State::parse("{\n\"format\": 3,\n\"units\": 7}")
                .unwrap_err()
                .line,
            Some(3)
        );
    }
}
