//! The synthetic benchmark of plan §13, and the checks of its generator.
//!
//! The generator's checks run in tier 1 (the two recorded shapes) and tier
//! 2 (the large repository). The benchmarks are `#[ignore]` and run only
//! with `VITRIFY_BENCH=1`, by hand:
//!
//! ```text
//! VITRIFY_BENCH=1 cargo test -p vitrify-cli --test bench -- --ignored --nocapture --test-threads 1
//! ```
//!
//! `VITRIFY_BENCH_SCALE=0.1` divides every sleep by 10, so a shape runs in
//! minutes; the full-scale figures are the ones that count.
//! `VITRIFY_BENCH_JOBS` sets `run.jobs` (default 0, one per core).
//! Each benchmark prints a table of its measures against their targets.

mod bench_kit;
mod support;

use bench_kit::measure::{self, Table, secs};
use bench_kit::{Shape, apply_change, build, needing_tests, plan_at_main, record_state};
use support::Env;

fn benchmarking() -> bool {
    let on = std::env::var("VITRIFY_BENCH").as_deref() == Ok("1");
    if !on {
        eprintln!("skipped: set VITRIFY_BENCH=1 to run the benchmark");
    }
    on
}

fn bench_env(env: &mut Env) {
    let jobs = std::env::var("VITRIFY_BENCH_JOBS").unwrap_or_else(|_| "0".into());
    env.set("VITRIFY_RUN_JOBS", &jobs);
}

/// `vitrify lint` exits 0 and says it is clean.
fn assert_lint_clean(env: &Env, sdds: usize) {
    let out = env.vitrify(&["lint"]).output().unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success() && stdout.starts_with(&format!("lint clean: {sdds} SDD")),
        "lint: {stdout}{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// The checks every shape passes: lint clean; with the recorded state,
/// nothing to generate or test; after the change, exactly the regenerated
/// units to generate and nothing to test yet; a reference file for every
/// owned path, and a defect file for every planted one.
fn check_shape(shape: Shape) -> (bench_kit::Built, Env) {
    let built = build(shape, 1.0);
    let env = built.env();
    let shape = &built.shape;
    let sdds = shape.sdds.len();
    assert_lint_clean(&env, sdds);
    record_state(&env, shape);
    assert_lint_clean(&env, sdds);
    let plan = plan_at_main(&env);
    assert!(bench_kit::wanting_sessions(&plan).is_empty());
    assert!(needing_tests(&plan).is_empty());
    apply_change(&env, shape, 1.0, "A");
    let plan = plan_at_main(&env);
    assert_eq!(bench_kit::wanting_sessions(&plan), shape.regenerated());
    // an SDD is to be tested when units of its own or upstream need code
    let due: std::collections::BTreeSet<String> = shape
        .sdds
        .iter()
        .filter(|s| {
            shape
                .with_upstream(&s.slug)
                .iter()
                .any(|u| !shape.sdd(u).regen.is_empty())
        })
        .map(|s| s.slug.clone())
        .collect();
    assert_eq!(needing_tests(&plan), due);
    for s in &shape.sdds {
        assert_eq!(plan.sdd(&s.slug).unwrap().units.len() as u32, s.units);
        for n in 1..=s.units {
            let regen = s.regen.iter().find(|r| r.unit == n);
            for path in bench_kit::owned(shape, &s.slug, n) {
                let reference =
                    std::fs::read_to_string(built.root().join("reference").join(&path)).unwrap();
                let committed = env.read(&path).unwrap();
                let rewrites = regen.is_some_and(|r| r.work == bench_kit::Work::Copy);
                assert_eq!(reference != committed, rewrites, "{path}");
                if let Some(plant) = regen.and_then(|r| r.plant) {
                    let defect = built.root().join("defects").join(plant.kind()).join(&path);
                    assert!(defect.is_file(), "{}", defect.display());
                }
            }
        }
    }
    let script = shape.stub_script(1.0);
    for unit in shape.regenerated() {
        assert!(script.contains(&format!("{unit}#*=sleep:")), "{unit}");
    }
    (built, env)
}

#[test]
fn nov23_shape_is_consistent() {
    let (built, env) = check_shape(bench_kit::nov23());
    let shape = &built.shape;
    assert_eq!(shape.unit_count(), 18);
    assert_eq!(shape.regenerated().len(), 4);
    // 175 s for the slowest session, then build 4 s and lint and suite 1 + 95 s
    // beside the four units' rows (at most 17 s)
    assert_eq!(shape.ideal_bound(1.0), 275_000);
    assert_eq!(shape.ideal_bound(0.1), 27_500);
    // the change edits one contract, which only the four consume
    let changed = env.git(&["diff", "--name-only", "HEAD~1", "HEAD"]);
    assert_eq!(changed.lines().count(), 1, "{changed}");
    assert!(changed.contains("/contracts/"), "{changed}");
}

#[test]
fn nov26_shape_is_consistent() {
    let (built, env) = check_shape(bench_kit::nov26());
    let shape = &built.shape;
    assert_eq!(shape.sdds.len(), 7);
    assert_eq!(shape.unit_count(), 227);
    assert_eq!(shape.regenerated().len(), 16);
    assert_eq!(shape.depth(), 4);
    // s2: 1 + 18 s, then lint and suite 6 + 514 s, after s1's slowest session, 115 s
    assert_eq!(shape.ideal_bound(1.0), 654_000);
    let changed = env.git(&["diff", "--name-only", "HEAD~1", "HEAD"]);
    assert_eq!(changed.lines().count(), 16, "{changed}");
}

#[test]
fn the_defect_shape_plants_two_defects() {
    let (built, _env) = check_shape(bench_kit::nov26_defects());
    let script = built.shape.stub_script(1.0);
    assert!(
        script.contains("s3:U-008#1=sleep:78000+defect:row"),
        "{script}"
    );
    assert!(
        script.contains("s1:U-024#1=sleep:115000+defect:named"),
        "{script}"
    );
}

#[test]
fn the_scale_divides_every_sleep() {
    let built = build(bench_kit::nov23(), 0.1);
    let sdd = std::fs::read_to_string(built.root().join("repo/specs/s1/sdd.md")).unwrap();
    assert!(
        sdd.contains("  test: sleep 9.5 && ! grep -rl DEFECT src/s1/\n"),
        "{sdd}"
    );
    assert!(sdd.contains("  build: sleep 0.4\n"), "{sdd}");
    assert!(sdd.contains("  bootstrap: none\n"), "{sdd}");
    let unit =
        std::fs::read_to_string(built.root().join("repo/specs/s1/units/U-013-records.md")).unwrap();
    assert!(
        unit.contains("`sleep 1.7 && grep -q 'ok$' src/s1/u013.txt`"),
        "{unit}"
    );
    let script = built.shape.stub_script(0.1);
    assert!(script.contains("s1:U-013#*=sleep:15300+noop"), "{script}");
    assert!(script.contains("s1:U-007#*=sleep:17500+copy"), "{script}");
}

/// The figures computed from a run's events, over a hand-written run of the
/// single-SDD chain: two landings, a pass, and a second pass at the same
/// key.
#[test]
fn the_figures_come_from_the_events() {
    use serde_json::json;
    let seen = |at: u64, ev: serde_json::Value| measure::Seen { at, ev };
    let stub = |end: bool, subject: &str, ms: u128| measure::StubLine {
        end,
        role: "generate".into(),
        subject: subject.into(),
        n: 1,
        ms,
    };
    let spawn = 1_000_000;
    let r = measure::Run {
        spawn_ms: spawn,
        wall_ms: 300_000,
        code: Some(0),
        stdout: String::new(),
        stderr: String::new(),
        dir: None,
        events: vec![
            seen(900, json!({"event": "dispatched", "sdd": "s1", "unit": "U-007"})),
            seen(166_000, json!({"event": "landed", "sdd": "s1", "unit": "U-015"})),
            seen(176_000, json!({"event": "landed", "sdd": "s1", "unit": "U-007"})),
            seen(176_100, json!({"event": "test-started", "sdd": "s1", "pass": 1})),
            seen(
                293_600,
                json!({"event": "test-finished", "sdd": "s1", "pass": 1, "passed": true, "millis": 117_500}),
            ),
            seen(293_700, json!({"event": "test-started", "sdd": "s1", "pass": 2})),
            seen(
                294_000,
                json!({"event": "test-finished", "sdd": "s1", "pass": 2, "passed": true, "millis": 300}),
            ),
        ],
        stub: vec![
            stub(false, "s1:U-007", spawn + 800),
            stub(true, "s1:U-015", spawn + 165_990),
            stub(true, "s1:U-007", spawn + 175_950),
        ],
        report: "Complete.\n  s1  published\nfirst pass  1 of 1 tested SDDs passed their first test pass\n\
                 4m55s · generate 2m56s · test 1m58s · 0 repair cycles · $0.04\n"
            .into(),
    };
    let shape = bench_kit::nov23();
    assert_eq!(r.first_session_ms(), Some(800));
    assert_eq!(r.landing_ms(), vec![10, 50]);
    // the last pass that passed counts: 176 s + 0.3 s
    assert_eq!(r.measured_bound(&shape), 176_300);
    assert_eq!(r.passes(&shape)["s1"], (2, 2));
    assert_eq!(r.verdict(), "Complete.");
    assert_eq!(r.report_figures().len(), 2);
    let mut table = Table::new("t");
    measure::run_rows(&mut table, &shape, 1.0, &r);
    let text = table.render();
    assert!(text.contains("landing one session"), "{text}");
    assert!(text.contains("most 2"), "{text}");
}

/// The files under `dir` and their bytes.
fn tree_size(dir: &std::path::Path) -> (u64, u64) {
    let mut total = (0, 0);
    for entry in std::fs::read_dir(dir).unwrap().flatten() {
        let path = entry.path();
        let (f, b) = if path.is_dir() {
            tree_size(&path)
        } else {
            (1, entry.metadata().unwrap().len())
        };
        total = (total.0 + f, total.1 + b);
    }
    total
}

/// The large repository: 22 SDDs, 626 units, lint clean, and `vitrify plan`
/// timed on it, clean and with one unit of every SDD to generate.
#[test]
#[ignore]
fn large_shape_lints_clean_and_plans() {
    let shape = bench_kit::large(&[1, 2]);
    assert_eq!(shape.sdds.len(), 22);
    assert_eq!(shape.unit_count(), 626);
    let started = std::time::Instant::now();
    let built = build(shape, 1.0);
    let env = built.env();
    record_state(&env, &built.shape);
    let made = started.elapsed();
    let mut table = Table::new(format!(
        "large shape: 22 SDDs, 626 units, depth {} (built in {})",
        built.shape.depth(),
        secs(made.as_millis() as u64)
    ));
    let (files, bytes) = tree_size(&env.repo.join("specs"));
    table.row(
        "spec files",
        "",
        format!("{files} files, {:.1} MB", bytes as f64 / 1e6),
        None,
    );
    let (lint, _) = measure::time_command(3, || assert_lint_clean(&env, 22));
    let out = env.vitrify(&["lint"]).output().unwrap();
    table.row(
        "vitrify lint",
        "",
        format!(
            "median {}, {} lines of output",
            secs(lint),
            String::from_utf8_lossy(&out.stdout).lines().count()
        ),
        None,
    );
    let plan = |env: &Env| {
        let out = env.vitrify(&["plan", "--json"]).output().unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    };
    let (clean, all) = measure::time_command(5, || plan(&env));
    table.row(
        "vitrify plan, nothing to do",
        "≤ 1 s",
        format!("median {} of {all:?} ms", secs(clean)),
        Some(clean <= 1000),
    );
    let wave = built.shape.wave(1);
    apply_change(&env, &wave, 1.0, "A");
    assert_eq!(
        bench_kit::wanting_sessions(&plan_at_main(&env)),
        wave.regenerated()
    );
    let (changed, all) = measure::time_command(5, || plan(&env));
    table.row(
        "vitrify plan, 22 units to generate",
        "≤ 1 s",
        format!("median {} of {all:?} ms", secs(changed)),
        Some(changed <= 1000),
    );
    println!("{}", table.render());
}

/// Runs a recorded shape at the scale asked for, then a run with nothing to
/// do, and prints the table.
fn bench_shape(shape: Shape) {
    let scale = bench_kit::scale();
    let name = shape.name;
    let mut ready = bench_kit::ready(shape, scale);
    bench_env(&mut ready.env);
    let env = &ready.env;
    let shape = &ready.built.shape;
    let r = measure::run(env);
    let mut table = Table::new(format!(
        "{name} at scale {scale}: {} SDDs, {} units, {} regenerated, {} workers, jobs {}",
        shape.sdds.len(),
        shape.unit_count(),
        shape.regenerated().len(),
        env.var("VITRIFY_RUN_WORKERS").unwrap_or("20"),
        env.var("VITRIFY_RUN_JOBS").unwrap_or("0"),
    ));
    measure::run_rows(&mut table, shape, scale, &r);
    let again = measure::run(env);
    measure::idle_rows(&mut table, &again);
    println!("{}", table.render());
    println!("report:\n{}", r.report);
    assert!(
        matches!(r.code, Some(0) | Some(2)),
        "{}",
        measure::describe(&r)
    );
}

#[test]
#[ignore]
fn bench_nov23() {
    if benchmarking() {
        bench_shape(bench_kit::nov23());
    }
}

#[test]
#[ignore]
fn bench_nov26() {
    if benchmarking() {
        bench_shape(bench_kit::nov26());
    }
}

#[test]
#[ignore]
fn bench_nov26_defects() {
    if benchmarking() {
        bench_shape(bench_kit::nov26_defects());
    }
}

/// Start-up on the large repository: a run with nothing to do, the first
/// session with a cold pool, then with a warm one, and `vitrify plan`.
#[test]
#[ignore]
fn bench_large() {
    if !benchmarking() {
        return;
    }
    let built = build(bench_kit::large(&[1, 2]), 1.0);
    let mut env = built.env();
    bench_env(&mut env);
    let shape = &built.shape;
    record_state(&env, shape);
    let mut table = Table::new("large: 22 SDDs, 626 units, start-up and planning");

    let (plan, _) = measure::time_command(5, || {
        assert!(env.vitrify(&["plan"]).output().unwrap().status.success());
    });
    table.row(
        "vitrify plan",
        "≤ 1 s",
        format!("median {}", secs(plan)),
        Some(plan <= 1000),
    );
    let idle = measure::run(&env);
    measure::idle_rows(&mut table, &idle);

    apply_change(&env, &shape.wave(1), 1.0, "A");
    let cold = measure::run(&env);
    let first = cold.first_session_ms().unwrap_or(u64::MAX);
    table.row(
        "to the first session, cold pool",
        "",
        format!("{} · {}", secs(first), cold.verdict()),
        None,
    );

    apply_change(&env, &shape.wave(2), 1.0, "B");
    let warm = measure::run(&env);
    let first = warm.first_session_ms().unwrap_or(u64::MAX);
    table.row(
        "to the first session, warm pool",
        "≤ 2 s",
        format!("{} · {}", secs(first), warm.verdict()),
        Some(first <= 2000),
    );
    measure::startup_rows(&mut table, "cold pool", &cold);
    measure::startup_rows(&mut table, "warm pool", &warm);
    measure::landing_rows(&mut table, &warm);
    let passes: usize = warm.passes(shape).values().map(|p| p.0).sum();
    table.row(
        "warm run",
        "",
        format!(
            "{} · {} sessions · {passes} test passes · {} published",
            secs(warm.wall_ms),
            warm.count("dispatched"),
            warm.count("published")
        ),
        None,
    );
    let idle = measure::run(&env);
    measure::idle_rows(&mut table, &idle);
    println!("{}", table.render());
    for r in [&cold, &warm] {
        assert!(r.code == Some(0), "{}", measure::describe(r));
    }
}

/// Landing in process, one session at a time with nothing queued: the whole
/// landing (`land::land`), and beside it a full re-read of the facts at the
/// new head (`land::facts_at`: the spec model read and every unit planned),
/// which must give the facts the landing kept from its model.
#[test]
#[ignore]
fn bench_landing() {
    use vitrify_cli::engine::job::{Role, UnitRef};
    use vitrify_cli::engine::land;
    if !benchmarking() {
        return;
    }
    let mut table = Table::new("landing in process, one at a time");
    for shape in [
        bench_kit::nov23(),
        bench_kit::nov26(),
        bench_kit::large(&[1, 2]),
    ] {
        let name = shape.name;
        let ready = bench_kit::ready(shape, 1.0);
        let ctx = ready.env.ctx("run-20261127T000000Z-p2");
        let rc = ctx.repo_ctx();
        land::carry_over(&rc, None, &[], None).unwrap();
        let (mut whole, mut facts, mut kept) = (Vec::new(), Vec::new(), Vec::new());
        for unit in ready.built.shape.regenerated().into_iter().take(8) {
            let (slug, id) = unit.split_once(':').unwrap();
            let n: u32 = id[2..].parse().unwrap();
            let base = ctx.lock.lock().unwrap().work.clone();
            let wt = ctx.pool.checkout(&ctx, 0, &base).unwrap();
            for path in bench_kit::owned(&ready.built.shape, slug, n) {
                let from = ready.built.root().join("reference").join(&path);
                std::fs::copy(from, wt.join(&path)).unwrap();
            }
            let t = std::time::Instant::now();
            let out = land::land(&rc, &UnitRef::new(slug, id), Role::Generate, &wt, &base).unwrap();
            whole.push(t.elapsed().as_millis() as u64);
            let t = std::time::Instant::now();
            let full = land::facts_at(&rc, &out.head, out.seq).unwrap();
            assert_eq!(out.facts, full, "{unit}: the facts kept from the model");
            facts.push(t.elapsed().as_millis() as u64);
            let t = std::time::Instant::now();
            land::facts_after(&rc, &rc.model(), &out.head, out.seq).unwrap();
            kept.push(t.elapsed().as_millis() as u64);
        }
        let (wm, wx) = measure::median_max(&whole);
        let (fm, fx) = measure::median_max(&facts);
        let (km, kx) = measure::median_max(&kept);
        table.row(
            &format!("{name}: one landing"),
            "≤ 200 ms",
            format!(
                "land median {wm} ms, max {wx} ms · of it facts kept {km}/{kx} ms · a full re-read {fm}/{fx} ms · {} landings",
                whole.len()
            ),
            Some(wx <= 200),
        );
    }
    println!("{}", table.render());
}
