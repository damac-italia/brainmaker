// SPDX-License-Identifier: GPL-3.0-or-later

//! Prints what the diagnose command reads of one client as lines.

use crate::diagnostics::word;
use crate::remote;

use super::diagnose::{Diagnosis, LoggedEvent};
use super::findings::named;

/// The lines that `diagnose` prints for one client. Every value from the
/// server loses its control characters.
pub fn diagnosis_lines(diagnosis: &Diagnosis) -> Vec<String> {
    use std::fmt::Write as _;

    let value = |text: &Option<String>| {
        text.as_deref()
            .map_or_else(|| "-".to_string(), remote::printable)
    };
    let number =
        |count: Option<u64>| count.map_or_else(|| "-".to_string(), |count| count.to_string());

    let mut lines = Vec::new();
    lines.push(format!(
        "{}  {}{}",
        diagnosis.operator.as_deref().unwrap_or("unregistered"),
        diagnosis.client_id,
        if diagnosis.retired { "  retired" } else { "" }
    ));
    lines.push(format!(
        "  server    last sync {}  version {}  notes stored {}",
        value(&diagnosis.last_sync_at),
        value(&diagnosis.brainmaker_version),
        diagnosis.notes_stored
    ));
    if let Some(removal) = &diagnosis.removal {
        let mut line = format!(
            "  removal   ordered {}  outbox {}  served {}",
            removal.ordered_at,
            word(&removal.outbox),
            value(&removal.served_at)
        );
        match &removal.report {
            None => line.push_str("  reported -"),
            Some(report) => {
                let _ = write!(
                    line,
                    "  reported {} {}  root {}  notes unsent {}",
                    word(&report.outcome),
                    report.received_at,
                    named(report.root.as_ref()),
                    number(report.notes_unsent)
                );
            }
        }
        lines.push(line);
    }
    match &diagnosis.report {
        None => lines.push("  report    none".to_string()),
        Some(report) => {
            lines.push(format!(
                "  report    received {}  read on the client at {}",
                report.received_at,
                value(&report.at)
            ));
            lines.push(format!(
                "  software  {}  {}",
                value(&report.version),
                value(&report.platform)
            ));
            lines.push(format!(
                "  content   {}  installed {}  {}",
                value(&report.content.installed_hash),
                value(&report.content.installed_at),
                match report.content.present {
                    Some(true) => "present",
                    Some(false) => "missing",
                    None => "-",
                }
            ));
            lines.push(format!(
                "  link      hook {}  block {}  skills {}  agent {}",
                named(report.link.hook.as_ref()),
                named(report.link.block.as_ref()),
                number(report.link.skills),
                named(report.link.agent.as_ref())
            ));
            lines.push(format!(
                "  outbox    waiting {}  rejected {}  sent {}  ignored {}  last push {}  operator {}",
                number(report.outbox.waiting),
                number(report.outbox.rejected),
                number(report.outbox.sent),
                number(report.outbox.ignored),
                value(&report.outbox.last_push_at),
                match report.outbox.operator {
                    Some(true) => "named",
                    Some(false) => "not named",
                    None => "-",
                }
            ));
        }
    }
    if diagnosis.findings.is_empty() {
        lines.push("  finding   none".to_string());
    }
    for finding in &diagnosis.findings {
        lines.push(format!("  finding   {finding}"));
    }
    for event in &diagnosis.events {
        lines.push(format!("  log       {}", event_line(event)));
    }
    lines
}

/// One line of the run log: the time, the command, what it did, and then each
/// value that the line holds.
fn event_line(event: &LoggedEvent) -> String {
    use std::fmt::Write as _;

    let mut line = format!(
        "{}  {}  {}",
        event.at,
        word(&event.command),
        word(&event.code)
    );
    if let Some(cause) = &event.cause {
        let _ = write!(line, "  {}", word(cause));
    }
    if let Some(status) = event.status {
        let _ = write!(line, "  HTTP {status}");
    }
    if let Some(rule) = &event.rule {
        let _ = write!(line, "  rule {}", word(rule));
    }
    if let Some(count) = event.count {
        let _ = write!(line, "  count {count}");
    }
    if let Some(hash) = &event.hash {
        let _ = write!(line, "  {}", remote::printable(hash));
    }
    if let Some(version) = &event.version {
        let _ = write!(line, "  {}", remote::printable(version));
    }
    line
}
