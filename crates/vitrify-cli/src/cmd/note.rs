//! `vitrify note`: a session leaves a note for the sessions after it, or
//! reads the notes of its SDD and its upstream SDDs.
//!
//! `vitrify note "<text>"` appends to the SDD's notes log, which the run
//! keeps and shows to every later generate or repair prompt of the SDD and
//! of the SDDs downstream of it; `vitrify note` prints the notes, newest
//! last. It runs inside a session only, through the run's control socket.

use crate::cli::NoteArgs;
use crate::cmd::check::session_vars;
use crate::engine::control::{self, Request};
use crate::exit;

pub fn run(args: &NoteArgs) -> anyhow::Result<u8> {
    let (socket, session) = session_vars()?;
    let text = args.text.join(" ");
    let request = if text.trim().is_empty() {
        Request::Notes { session }
    } else {
        Request::Note {
            session,
            text: text.trim().to_string(),
        }
    };
    let (answer, _) = control::ask(&socket, &request)?;
    if !answer.ok {
        return Err(exit::refuse(
            answer.error.unwrap_or_else(|| "the run refused".into()),
            "run vitrify note from the session the run started",
        ));
    }
    match answer.notes {
        Some(notes) if notes.is_empty() => println!("no notes yet"),
        Some(notes) => {
            for n in notes {
                println!("{n}");
            }
        }
        None => println!("noted"),
    }
    Ok(exit::OK)
}
