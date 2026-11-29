//! vitrify: build decision-complete specs with concurrent coding agents.

fn main() -> std::process::ExitCode {
    std::process::ExitCode::from(vitrify_cli::run())
}
