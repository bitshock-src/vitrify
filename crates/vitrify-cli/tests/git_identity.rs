//! Commits get the user's git identity, or `vitrify <vitrify@local>` when
//! none is configured. The one test in this binary clears the identity from
//! its own environment, which no other test shares.

mod git_util;

use git_util::repo;
use vitrify_cli::git::{Repo, TreeEntry};

#[test]
fn commits_fall_back_to_a_fixed_identity_only_when_none_is_configured() {
    // SAFETY: the only test of this binary, set before any thread starts
    unsafe {
        std::env::set_var("GIT_CONFIG_GLOBAL", "/dev/null");
        std::env::set_var("GIT_CONFIG_NOSYSTEM", "1");
        for var in [
            "GIT_AUTHOR_NAME",
            "GIT_AUTHOR_EMAIL",
            "GIT_COMMITTER_NAME",
            "GIT_COMMITTER_EMAIL",
            "EMAIL",
        ] {
            std::env::remove_var(var);
        }
    }
    let fx = repo();
    let commit = |repo: &Repo| {
        let mut b = repo.commit_builder(Some("HEAD")).unwrap();
        b.put_bytes("x.txt", TreeEntry::FILE, b"x\n".to_vec());
        b.commit(&[&fx.head()], "x", &[]).unwrap()
    };
    let who = |commit: &str| fx.git(&["log", "-1", "--format=%an <%ae> / %cn <%ce>", commit]);

    let none = commit(&Repo::open(&fx.root).unwrap());
    assert_eq!(
        who(&none),
        "vitrify <vitrify@local> / vitrify <vitrify@local>"
    );

    fx.git(&["config", "user.name", "Ada Lovelace"]);
    fx.git(&["config", "user.email", "ada@example.com"]);
    let configured = commit(&Repo::open(&fx.root).unwrap());
    assert_eq!(
        who(&configured),
        "Ada Lovelace <ada@example.com> / Ada Lovelace <ada@example.com>"
    );
}
