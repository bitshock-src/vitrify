//! `vitrify init`: sets this machine up, once. It writes
//! `~/.vitrify/config.toml` with every setting at its default and the
//! shipped role profiles, then probes git, each harness CLI and each role,
//! and records what works in the same file. It refuses an existing
//! `config.toml`: the file is the user's from then on, and `vitrify probe`
//! brings its record up to date.

use serde::Serialize;

use crate::cli::InitArgs;
use crate::cmd::probe::{self, Check};
use crate::config::{self, DEFAULT_CONFIG, Layer};
use crate::exit;
use crate::harness::{ProbeRecord, Profiles};
use crate::home;

#[derive(Serialize)]
struct Json<'a> {
    ok: bool,
    checks: &'a [Check],
    record: &'a ProbeRecord,
}

pub fn run(args: &InitArgs) -> anyhow::Result<u8> {
    let home = home::dir()?;
    let path = home::config_path(&home);
    if path.exists() {
        return Err(exit::refuse(
            format!("{} exists: this machine is set up", path.display()),
            format!(
                "vitrify probe checks it again; to start over, move {} aside, then vitrify init",
                path.display()
            ),
        ));
    }
    // a repository's settings file that does not parse stops init as it
    // stops every command
    config::current()?;

    // the defaults first: a probe cut short leaves a working file, which
    // `vitrify probe` completes
    home::write_config(&home, DEFAULT_CONFIG)?;
    let table = config::parse(DEFAULT_CONFIG, &path, Layer::Home)?;
    let profiles = Profiles::from_layers(&[(&table, path.display().to_string())])?;

    let probed = probe::probe_machine(&profiles, &path);
    let failed = probed.failed();
    let text = probe::updated_text(DEFAULT_CONFIG, &probed.record, &path)?;
    home::write_config(&home, &text)?;

    if args.json {
        let json = Json {
            ok: !failed,
            checks: &probed.checks,
            record: &probed.record,
        };
        println!("{}", serde_json::to_string_pretty(&json)?);
    } else {
        for c in &probed.checks {
            println!("{}", c.line());
        }
        println!(
            "wrote {} with every setting at its default and this probe",
            path.display()
        );
    }
    Ok(if failed { exit::FINDINGS } else { exit::OK })
}
