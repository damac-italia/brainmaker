// SPDX-License-Identifier: GPL-3.0-or-later

//! The `push` command: sends the notes in the outbox to the server now.

use crate::config::Config;
use crate::diagnostics;
use crate::outbox;

use super::CommandError;

/// Sends the notes in the outbox now.
///
/// It fails when a note had to stay, so a person who runs it sees the
/// reason in the exit code as well as in the text.
pub(crate) fn push(config: &Config, log: &dyn Fn(&str)) -> Result<(), CommandError> {
    let pushed = outbox::push(config, log);
    let mut run = diagnostics::Run::new(diagnostics::Command::Push);
    run.pushed(&pushed);
    run.save(config);
    let pushed = pushed?;
    if pushed.busy {
        log("Another brainmaker run is sending the notes, so this one sent none.");
        return Ok(());
    }
    if pushed.settling > 0 {
        log(&format!(
            "{} note(s) changed in the last minute, and wait for the next run.",
            pushed.settling
        ));
    }
    if let Some(reason) = pushed.stopped {
        return Err(CommandError::PushStopped { reason });
    }
    if pushed.sent.is_empty() && pushed.rejected.is_empty() && pushed.settling == 0 {
        log(&format!(
            "No note waits in {}.",
            config.outbox_dir().display()
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::commands::fixtures::{logged, outbox_routes, paths, quiet, settled_note};
    use crate::commands::{Recorded, record};
    use crate::link::LinkError;
    use crate::testutil::{Route, Server, temp_dir};

    #[test]
    fn push_and_link_leave_their_lines_and_send_no_report() {
        let mut routes = outbox_routes();
        routes.push(Route::post("/diagnostics", r#"{"stored":1,"dropped":0}"#));
        let server = Server::start(routes);
        let dir = temp_dir("main-push-lines");
        let config = Config::for_test_with_credentials(&dir, &server.base(), &server.base());
        settled_note(&config, "2026-09-30-a.md");

        push(&config, &quiet).unwrap();
        record(&config, &Recorded::LINK, &Ok(()));
        record::<()>(&config, &Recorded::UNLINK, &Err(LinkError::NoHome));

        assert_eq!(logged(&config), ["push.sent", "link.done", "unlink.failed"]);
        assert!(!paths(&server).iter().any(|p| p == "/diagnostics"));
        fs::remove_dir_all(&dir).unwrap();
    }
}
