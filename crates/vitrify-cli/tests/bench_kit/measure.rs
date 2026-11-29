//! Measuring a `vitrify run`: its events as they appear, stamped to the
//! millisecond by a thread that tails `events.jsonl` (the events' own `ts`
//! has whole seconds), the stub's log of session starts and ends, and the
//! figures of plan §13 computed from them.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::Value;
use vitrify_cli::engine::runs;

use super::Shape;
use crate::support::Env;

/// Milliseconds since the epoch.
pub fn epoch_ms() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis()
}

/// An event and when the tail saw it, in milliseconds since the run was
/// spawned.
#[derive(Debug, Clone)]
pub struct Seen {
    pub at: u64,
    pub ev: Value,
}

impl Seen {
    pub fn kind(&self) -> &str {
        self.ev["event"].as_str().unwrap_or("")
    }

    pub fn str(&self, key: &str) -> &str {
        self.ev[key].as_str().unwrap_or("")
    }
}

/// One line of the stub's log: `start|end <role> <subject> <n> <epoch ms>`.
#[derive(Debug, Clone)]
pub struct StubLine {
    pub end: bool,
    pub role: String,
    pub subject: String,
    pub n: u32,
    pub ms: u128,
}

fn parse_stub(line: &str) -> Option<StubLine> {
    let mut f = line.split_whitespace();
    let end = match f.next()? {
        "start" => false,
        "end" => true,
        _ => return None,
    };
    Some(StubLine {
        end,
        role: f.next()?.to_string(),
        subject: f.next()?.to_string(),
        n: f.next()?.parse().ok()?,
        ms: f.next()?.parse().ok()?,
    })
}

/// The run directories that exist now.
fn run_dirs(repo: &Path) -> BTreeSet<PathBuf> {
    std::fs::read_dir(runs::runs_dir(repo))
        .map(|d| d.flatten().map(|e| e.path()).collect())
        .unwrap_or_default()
}

/// The run's directory, once seen, and its events with when each was seen.
type Tailed = (Option<PathBuf>, Vec<(u128, Value)>);

/// Tails the events of the first run directory that did not exist when it
/// started. (Job ids sort by name, which two runs in one second need not
/// do, so the newest name is not always the new run.)
struct Tail {
    stop: Arc<AtomicBool>,
    seen: Arc<Mutex<Tailed>>,
    thread: std::thread::JoinHandle<()>,
}

impl Tail {
    fn start(repo: PathBuf) -> Tail {
        let before = run_dirs(&repo);
        let stop = Arc::new(AtomicBool::new(false));
        let seen = Arc::new(Mutex::new((None, Vec::new())));
        let (s, out) = (stop.clone(), seen.clone());
        let thread = std::thread::spawn(move || {
            let mut file: Option<std::fs::File> = None;
            let mut pending = Vec::new();
            let mut at = 0u64;
            loop {
                let last = s.load(Ordering::SeqCst);
                if file.is_none()
                    && let Some(dir) = run_dirs(&repo).difference(&before).next()
                {
                    file = std::fs::File::open(dir.join("events.jsonl")).ok();
                    if file.is_some() {
                        out.lock().unwrap().0 = Some(dir.clone());
                    }
                }
                if let Some(f) = file.as_mut() {
                    let mut buf = Vec::new();
                    if f.seek(SeekFrom::Start(at)).is_ok() && f.read_to_end(&mut buf).is_ok() {
                        at += buf.len() as u64;
                        pending.extend(buf);
                        let now = epoch_ms();
                        while let Some(i) = pending.iter().position(|&b| b == b'\n') {
                            let line: Vec<u8> = pending.drain(..=i).collect();
                            if let Ok(v) = serde_json::from_slice(&line) {
                                out.lock().unwrap().1.push((now, v));
                            }
                        }
                    }
                }
                if last {
                    return;
                }
                std::thread::sleep(Duration::from_millis(3));
            }
        });
        Tail { stop, seen, thread }
    }

    fn finish(self) -> Tailed {
        self.stop.store(true, Ordering::SeqCst);
        self.thread.join().unwrap();
        Arc::try_unwrap(self.seen).unwrap().into_inner().unwrap()
    }
}

/// One `vitrify run`, measured.
pub struct Run {
    pub spawn_ms: u128,
    pub wall_ms: u64,
    pub code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
    /// The run's directory under `.vitrify/runs/`.
    pub dir: Option<PathBuf>,
    pub events: Vec<Seen>,
    /// The stub's lines written during this run.
    pub stub: Vec<StubLine>,
    pub report: String,
}

/// Runs `vitrify run` to its end, watching it.
pub fn run(env: &Env) -> Run {
    let tail = Tail::start(env.repo.clone());
    let spawn_ms = epoch_ms();
    let started = Instant::now();
    let child = env.spawn_run();
    let out = child.wait_with_output().unwrap();
    let wall_ms = started.elapsed().as_millis() as u64;
    std::thread::sleep(Duration::from_millis(20));
    let (dir, seen) = tail.finish();
    let report = dir
        .as_ref()
        .and_then(|d| std::fs::read_to_string(d.join("report.txt")).ok())
        .unwrap_or_default();
    let events = seen
        .into_iter()
        .map(|(ms, ev)| Seen {
            at: ms.saturating_sub(spawn_ms) as u64,
            ev,
        })
        .collect();
    let stub = env
        .stub_log()
        .iter()
        .filter_map(|l| parse_stub(l))
        .filter(|l| l.ms >= spawn_ms)
        .collect();
    Run {
        spawn_ms,
        wall_ms,
        code: out.status.code(),
        stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
        dir,
        events,
        stub,
        report,
    }
}

impl Run {
    pub fn of(&self, kind: &str) -> impl Iterator<Item = &Seen> {
        self.events.iter().filter(move |e| e.kind() == kind)
    }

    pub fn count(&self, kind: &str) -> usize {
        self.of(kind).count()
    }

    /// From the spawn to the first session's start, by the stub's clock.
    pub fn first_session_ms(&self) -> Option<u64> {
        self.stub
            .iter()
            .filter(|l| !l.end && l.role != "judge")
            .map(|l| (l.ms - self.spawn_ms) as u64)
            .min()
    }

    /// The last landing, since the spawn.
    pub fn last_landing_ms(&self) -> Option<u64> {
        self.of("landed").map(|e| e.at).max()
    }

    /// For each landing, from the end of its session (the stub's last
    /// line) to the moment its `landed` event was seen: the harness's exit,
    /// the report's parsing, the landing and the event.
    pub fn landing_ms(&self) -> Vec<u64> {
        self.landings()
            .into_iter()
            .map(|(end, seen)| seen - end)
            .collect()
    }

    /// Each landing as `(its session's end, its event seen)`, since the
    /// spawn, in the order seen.
    fn landings(&self) -> Vec<(u64, u64)> {
        let mut out: Vec<(u64, u64)> = self
            .of("landed")
            .filter_map(|e| {
                let subject = format!("{}:{}", e.str("sdd"), e.str("unit"));
                let seen = self.spawn_ms + u128::from(e.at);
                self.stub
                    .iter()
                    .filter(|l| l.end && l.subject == subject && l.ms <= seen)
                    .map(|l| l.ms)
                    .max()
                    .map(|end| ((end - self.spawn_ms) as u64, e.at))
            })
            .collect();
        out.sort_by_key(|l| l.1);
        out
    }

    /// For each landing, the time it took once it could start: landings
    /// write the work branch one at a time, so one starts at its session's
    /// end or at the previous landing, whichever is later. When sessions end
    /// together, [`Run::landing_ms`] holds the queue too; this does not.
    pub fn landing_service_ms(&self) -> Vec<u64> {
        let mut prev = 0;
        self.landings()
            .into_iter()
            .map(|(end, seen)| {
                let took = seen - end.max(prev).min(seen);
                prev = seen;
                took
            })
            .collect()
    }

    /// The lower bound of plan §13 from what happened: for each SDD, the
    /// time its last own or upstream unit landed plus its last passing test
    /// pass; the longest of those, in milliseconds.
    pub fn measured_bound(&self, shape: &Shape) -> u64 {
        shape
            .sdds
            .iter()
            .filter_map(|s| {
                let up = shape.with_upstream(&s.slug);
                let lands = self
                    .of("landed")
                    .filter(|e| up.contains(e.str("sdd")))
                    .map(|e| e.at)
                    .max()
                    .unwrap_or(0);
                let pass = self
                    .of("test-finished")
                    .filter(|e| e.str("sdd") == s.slug && e.ev["passed"] == true)
                    .filter_map(|e| e.ev["millis"].as_u64())
                    .last()?;
                Some(lands + pass)
            })
            .max()
            .unwrap_or(0)
    }

    /// Per SDD: the finished test passes, and the most of them made at one
    /// test key. A pass is at the key of the one before it when nothing of
    /// its own or upstream SDDs landed between their starts.
    pub fn passes(&self, shape: &Shape) -> BTreeMap<String, (usize, usize)> {
        let mut out = BTreeMap::new();
        for s in &shape.sdds {
            let up = shape.with_upstream(&s.slug);
            let finished: BTreeSet<u64> = self
                .of("test-finished")
                .filter(|e| e.str("sdd") == s.slug && e.ev["cancelled"] != true)
                .filter_map(|e| e.ev["pass"].as_u64())
                .collect();
            let starts: Vec<u64> = self
                .of("test-started")
                .filter(|e| e.str("sdd") == s.slug)
                .filter(|e| e.ev["pass"].as_u64().is_some_and(|p| finished.contains(&p)))
                .map(|e| e.at)
                .collect();
            let (mut most, mut run) = (usize::from(!starts.is_empty()), 1);
            for w in starts.windows(2) {
                let landed = self
                    .of("landed")
                    .any(|e| up.contains(e.str("sdd")) && e.at > w[0] && e.at <= w[1]);
                run = if landed { 1 } else { run + 1 };
                most = most.max(run);
            }
            out.insert(s.slug.clone(), (starts.len(), most));
        }
        out
    }

    /// The report's lines that carry the figures of plan §7.5.
    pub fn report_figures(&self) -> Vec<String> {
        self.report
            .lines()
            .filter(|l| {
                ["first pass", "failures", "sessions"]
                    .iter()
                    .any(|p| l.starts_with(p))
                    || l.contains(" · generate ")
            })
            .map(str::to_string)
            .collect()
    }

    /// The first line of the report: `Complete.` or `Blocked.`.
    pub fn verdict(&self) -> &str {
        self.report.lines().next().unwrap_or("")
    }
}

/// The median and the largest of `v`.
pub fn median_max(v: &[u64]) -> (u64, u64) {
    let mut v = v.to_vec();
    v.sort_unstable();
    let med = v.get(v.len() / 2).copied().unwrap_or(0);
    (med, v.last().copied().unwrap_or(0))
}

/// The median wall clock of `n` runs of a command, in milliseconds.
pub fn time_command(n: usize, mut f: impl FnMut()) -> (u64, Vec<u64>) {
    let mut all: Vec<u64> = (0..n)
        .map(|_| {
            let t = Instant::now();
            f();
            t.elapsed().as_millis() as u64
        })
        .collect();
    let med = median_max(&all).0;
    all.sort_unstable();
    (med, all)
}

pub fn secs(ms: u64) -> String {
    let s = ms as f64 / 1000.0;
    if s >= 60.0 {
        format!("{}m{:04.1}s", (s / 60.0).floor(), s % 60.0)
    } else {
        format!("{s:.3}s")
    }
}

/// A results table: measure, target, value, verdict.
#[derive(Default)]
pub struct Table {
    pub title: String,
    rows: Vec<[String; 4]>,
}

impl Table {
    pub fn new(title: impl Into<String>) -> Table {
        Table {
            title: title.into(),
            rows: Vec::new(),
        }
    }

    /// A row; `met` is `None` for a measure with no target.
    pub fn row(&mut self, measure: &str, target: &str, value: String, met: Option<bool>) {
        let verdict = match met {
            Some(true) => "met",
            Some(false) => "MISSED",
            None => "",
        };
        self.rows.push([
            measure.to_string(),
            target.to_string(),
            value,
            verdict.to_string(),
        ]);
    }

    pub fn render(&self) -> String {
        let mut w = [7, 6, 5, 0];
        for r in &self.rows {
            for (i, c) in r.iter().enumerate() {
                w[i] = w[i].max(c.chars().count());
            }
        }
        let pad = |s: &str, n: usize| format!("{s}{}", " ".repeat(n - s.chars().count()));
        let mut out = format!("\n== {} ==\n", self.title);
        let _ = writeln!(
            out,
            "{}  {}  {}",
            pad("measure", w[0]),
            pad("target", w[1]),
            pad("value", w[2])
        );
        for r in &self.rows {
            let _ = writeln!(
                out,
                "{}  {}  {}  {}",
                pad(&r[0], w[0]),
                pad(&r[1], w[1]),
                pad(&r[2], w[2]),
                r[3]
            );
        }
        out
    }
}

/// The rows every generating run reports: wall clock against both lower
/// bounds, the start-up, the landings, the test passes and the report's
/// figures.
pub fn run_rows(table: &mut Table, shape: &Shape, scale: f64, r: &Run) {
    let ideal = shape.ideal_bound(scale);
    let bound = r.measured_bound(shape);
    table.row("verdict", "Complete.", r.verdict().to_string(), None);
    table.row("wall clock", "", secs(r.wall_ms), None);
    table.row(
        "lower bound, as run",
        "",
        format!("{} (last own/upstream landing + test pass)", secs(bound)),
        None,
    );
    table.row(
        "lower bound, scripted",
        "",
        format!("{} (sessions and steps as scripted)", secs(ideal)),
        None,
    );
    let pct = |b: u64| 100.0 * (r.wall_ms as f64 - b as f64) / r.wall_ms.max(1) as f64;
    table.row(
        "scheduler overhead",
        "≤ 5%",
        format!(
            "{:.1}% of the wall clock over the bound as run; {:.1}% over the scripted one",
            pct(bound),
            pct(ideal)
        ),
        Some(pct(bound) <= 5.0),
    );
    if let Some(first) = r.first_session_ms() {
        table.row("to the first session", "", secs(first), None);
    }
    startup_rows(table, "this run", r);

    landing_rows(table, r);
    if let Some(last) = r.last_landing_ms() {
        table.row("last landing", "", secs(last), None);
    }
    let passes = r.passes(shape);
    let most = passes.values().map(|p| p.1).max().unwrap_or(0);
    let list: Vec<String> = passes
        .iter()
        .map(|(s, (n, k))| format!("{s} {n}/{k}"))
        .collect();
    table.row(
        "test passes per SDD per key",
        "1",
        format!("most {most}; passes/most-at-one-key: {}", list.join(" ")),
        Some(most <= 1),
    );
    for line in r.report_figures() {
        let (k, v) = line.split_once("  ").unwrap_or(("totals", &line));
        table.row(
            &format!("report: {}", k.trim()),
            "",
            v.trim().to_string(),
            None,
        );
    }
    let dispatched = r.count("dispatched");
    table.row("sessions dispatched", "", dispatched.to_string(), None);
    pass_rows(table, shape, r);
}

/// Start-up, in three spans: from the spawn to `run-started` (reading,
/// linting and planning the specs), from there to the first `dispatched`
/// (the work branch, its facts, the pool), and from there to the session's
/// start (resetting its worktree, spawning the harness).
pub fn startup_rows(table: &mut Table, label: &str, r: &Run) {
    let started = r.of("run-started").map(|e| e.at).next();
    let dispatched = r.of("dispatched").map(|e| e.at).min();
    let first = r.first_session_ms();
    let span = |a: Option<u64>, b: Option<u64>| match (a, b) {
        (Some(a), Some(b)) => secs(b.saturating_sub(a)),
        _ => "-".into(),
    };
    table.row(
        &format!("start-up spans, {label}"),
        "",
        format!(
            "to run-started {} · to dispatched {} · to the session {}",
            span(Some(0), started),
            span(started, dispatched),
            span(dispatched, first)
        ),
        None,
    );
}

/// Each SDD's last passing pass, by step: what its steps took, what they
/// add up to as the pass runs them (Bootstrap, Build, then Lint and Test
/// beside the rows), and the rest of the pass's time; and how long after
/// the landing that made it due the pass started.
pub fn pass_rows(table: &mut Table, shape: &Shape, r: &Run) {
    for s in &shape.sdds {
        let Some(fin) = r
            .of("test-finished")
            .filter(|e| e.str("sdd") == s.slug && e.ev["passed"] == true)
            .last()
        else {
            continue;
        };
        let pass = fin.ev["pass"].as_u64();
        let millis = fin.ev["millis"].as_u64().unwrap_or(0);
        let mut by = BTreeMap::<String, u64>::new();
        for e in r
            .of("step")
            .filter(|e| e.str("sdd") == s.slug && e.ev["pass"].as_u64() == pass)
        {
            let ms = e.ev["millis"].as_u64().unwrap_or(0);
            let v = by.entry(e.str("step").to_string()).or_default();
            *v = (*v).max(ms);
        }
        let get = |k: &str| by.get(k).copied().unwrap_or(0);
        let steps = get("bootstrap") + get("build") + (get("lint") + get("test")).max(get("row"));
        let started = r
            .of("test-started")
            .filter(|e| e.str("sdd") == s.slug && e.ev["pass"].as_u64() == pass)
            .map(|e| e.at)
            .next()
            .unwrap_or(0);
        let up = shape.with_upstream(&s.slug);
        let due = r
            .of("landed")
            .filter(|e| up.contains(e.str("sdd")) && e.at <= started)
            .map(|e| e.at)
            .max()
            .unwrap_or(0);
        let list: Vec<String> = by
            .iter()
            .map(|(k, v)| format!("{k} {}", secs(*v)))
            .collect();
        table.row(
            &format!("{} pass {}", s.slug, pass.unwrap_or(0)),
            "",
            format!(
                "{} = steps {} + {} other · started {} after its last landing · {}",
                secs(millis),
                secs(steps),
                secs(millis.saturating_sub(steps)),
                secs(started.saturating_sub(due)),
                list.join(", ")
            ),
            None,
        );
    }
}

/// Landing: the time one landing takes, and the latency from a session's
/// end to its landing, queue included.
pub fn landing_rows(table: &mut Table, r: &Run) {
    let service = r.landing_service_ms();
    let (med, max) = median_max(&service);
    table.row(
        "landing one session",
        "≤ 200 ms",
        format!("median {med} ms, max {max} ms over {}", service.len()),
        Some(max <= 200),
    );
    let (med, max) = median_max(&r.landing_ms());
    table.row(
        "session end to landed, queue included",
        "",
        format!("median {med} ms, max {max} ms"),
        None,
    );
}

/// The rows of a run with nothing to do.
pub fn idle_rows(table: &mut Table, r: &Run) {
    let quiet = r.count("dispatched") == 0 && r.count("step") == 0 && r.stub.is_empty();
    table.row(
        "a run with nothing to do",
        "≤ 1 s, no command run",
        format!(
            "{} · {} sessions, {} steps · {}",
            secs(r.wall_ms),
            r.count("dispatched"),
            r.count("step"),
            r.verdict()
        ),
        Some(r.wall_ms <= 1000 && quiet),
    );
}

/// A run's exit status and output, for a failure message.
pub fn describe(r: &Run) -> String {
    format!(
        "exit {:?}\nstdout:\n{}\nstderr:\n{}",
        r.code, r.stdout, r.stderr
    )
}
