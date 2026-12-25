// SPDX-License-Identifier: GPL-3.0-or-later

//! Names each cause that the server and the client's report show for a
//! client that sends no note, or that is not current.

use std::collections::BTreeMap;

use serde::Serialize;

use crate::cause::Cause;
use crate::diagnostics::{Agent, Code, word};
use crate::link::Presence;
use crate::outbox::Rule;
use crate::remote;
use crate::removal;
use crate::selfupdate;
use crate::version;

use super::diagnose::{LoggedEvent, Report};
use super::fleet::Client;
use super::removal_view::Removal;
use super::retire::FIRST_VERSION_WITH_REMOVAL;
use super::rules::instant;

/// The first version of this program that has push. An older client syncs,
/// and sends no note.
const FIRST_VERSION_WITH_PUSH: &str = "0.1.8";

/// How much older than the last sync a report may be, in seconds, before
/// `diagnose` says that the state it shows can be old. A client reports at
/// most twice an hour, so a day is far past any wait.
const STALE_REPORT_SECS: i64 = 24 * 60 * 60;

/// How long a client may go without a sync, in seconds, before `diagnose`
/// says that it stopped syncing. A machine can be off for a week-end or a
/// short leave.
const SILENT_SECS: i64 = 7 * 24 * 60 * 60;

/// What to check for an operator who works in Cowork.
///
/// `link` connects Claude through a `SessionStart` hook, and Cowork runs no
/// such hook. The report says nothing of a Cowork project, so the two
/// findings that a silent Cowork session leads to end with this sentence.
const COWORK_HINT: &str = "Cowork does not run the SessionStart hook. For an operator who works \
     in Cowork, check that the project links the folder ~/.brainmaker, that the instructions of \
     the project tell Claude to read the briefing and to write the note in the outbox, and that \
     the operator starts the work in that project.";

/// Names each cause that the server and the report show for a client that
/// sends no note, or that is not current.
///
/// The four causes that the server alone cannot see come first to mind: the
/// client is too old, `link` never connected Claude, every note broke a rule
/// on the machine, or no note was written at all.
pub(super) fn findings(
    client: &Client,
    removal: Option<&Removal>,
    report: Option<&Report>,
    events: &[LoggedEvent],
    generated_at: &str,
) -> Vec<String> {
    let mut found = Vec::new();
    if let Some(days) = silent_days(client, generated_at) {
        found.push(silent_finding(client, days));
    }
    found.extend(registry_findings(client, removal, events));
    if client.retired && removal.is_some() {
        return found;
    }
    let Some(report) = report else {
        found.push(no_report_finding(client, generated_at));
        return found;
    };
    report_findings(&mut found, client, report, events);
    found
}

/// The findings that the registry alone shows: a retired client, or one that
/// no operator holds.
fn registry_findings(
    client: &Client,
    removal: Option<&Removal>,
    events: &[LoggedEvent],
) -> Vec<String> {
    let mut found = Vec::new();
    if client.retired {
        found.push(
            "The registry marks this client as retired, so the server refuses its notes."
                .to_string(),
        );
        if let Some(removal) = removal {
            // A client under a removal order sends no more notes, so what the
            // report says about its hook and its outbox names no cause. The
            // report is older than the removal, and it stays in the lines
            // above for the admin to read.
            found.push(removal_finding(client, removal, events));
        }
    } else if client.operator.is_none() {
        found.push(
            "The registry names no operator for this client, so the server refuses its notes. \
             Register the client."
                .to_string(),
        );
    }
    found
}

/// The whole days since the last sync, when the client is not retired and
/// the fleet view is more than `SILENT_SECS` after it.
fn silent_days(client: &Client, generated_at: &str) -> Option<i64> {
    if client.retired {
        return None;
    }
    let synced = instant(client.last_seen_at.as_deref()?)?;
    let now = instant(generated_at)?;
    let seconds = now.saturating_sub(synced);
    (seconds > SILENT_SECS).then_some(seconds / 86_400)
}

/// The finding for a client that stopped syncing.
fn silent_finding(client: &Client, days: i64) -> String {
    format!(
        "This client last synced at {}, {days} days before this answer of the server. The \
         machine can be off, its Claude hook or its hourly agent can be gone, or the issuer \
         can refuse its credential. Everything below is as old as that.",
        remote::printable(client.last_seen_at.as_deref().unwrap_or("-"))
    )
}

/// The finding for a client that has no report: what its last sync says.
fn no_report_finding(client: &Client, generated_at: &str) -> String {
    match (&client.last_seen_at, &client.brainmaker_version) {
        (None, _) => "The server never saw this client sync.".to_string(),
        (Some(_), Some(named)) if version::is_newer(FIRST_VERSION_WITH_PUSH, named) => format!(
            "This client runs brainmaker {}. That version has no push, which came with \
             {FIRST_VERSION_WITH_PUSH}, so it sends no note and no report. Update it.",
            remote::printable(named)
        ),
        _ if silent_days(client, generated_at).is_some() => "The server holds no report from \
             this client. A server deletes a report 30 days after it came, unless its operator \
             chose another time, so an old one can be gone. Run sync on that machine to get a \
             new one."
            .to_string(),
        (Some(_), named) => format!(
            "The server holds no report from this client. Its last sync named {}, and a \
             version that sends reports sends one with its sync. So this client is too \
             old for reports, or its reports do not arrive. This brainmaker is {}.",
            named.as_deref().map_or_else(
                || "no version".to_string(),
                |named| format!("brainmaker {}", remote::printable(named))
            ),
            selfupdate::CURRENT_VERSION
        ),
    }
}

/// Adds what one client's report says about its state to `found`.
fn report_findings(
    found: &mut Vec<String>,
    client: &Client,
    report: &Report,
    events: &[LoggedEvent],
) {
    // A report that the syncs left behind describes the machine as it was.
    let behind = client
        .last_seen_at
        .as_deref()
        .and_then(instant)
        .zip(instant(&report.received_at))
        .is_some_and(|(synced, received)| synced.saturating_sub(received) > STALE_REPORT_SECS);
    if behind {
        found.push(format!(
            "The last report is from {}, and the client synced after it, at {}. Its newer \
             reports did not arrive, so the state below can be old.",
            report.received_at,
            client.last_seen_at.as_deref().unwrap_or("-")
        ));
    }

    match report.link.hook {
        Some(Presence::Absent) => found.push(format!(
            "The SessionStart hook of brainmaker is not in the Claude settings of that \
             machine. No Claude Code session there reads the briefing or learns of the outbox, \
             so Claude writes no note. Run link on that machine. The admin's own install has \
             no hook on purpose. {COWORK_HINT}"
        )),
        Some(Presence::Unknown) => found.push(
            "brainmaker could not read the Claude settings of that machine, so the report \
             does not say whether the SessionStart hook is there."
                .to_string(),
        ),
        Some(Presence::Present) | None => {}
    }

    outbox_findings(found, client, report, events);

    if let Some(runs) = &report.version
        && version::is_newer(selfupdate::CURRENT_VERSION, runs)
    {
        let mut text = format!(
            "That machine runs brainmaker {}, and this one runs {}.",
            remote::printable(runs),
            selfupdate::CURRENT_VERSION
        );
        if matches!(report.link.agent, Some(Agent::Absent | Agent::None)) {
            text.push_str(
                " It has no hourly agent, so it updates only when someone runs self-update.",
            );
        }
        found.push(text);
    }
    if report.events_dropped > 0 {
        found.push(format!(
            "The server did not know {} line(s) of the last report and dropped them. The \
             server is older than that client.",
            report.events_dropped
        ));
    }
}

/// Adds what one client's report says about its outbox to `found`.
fn outbox_findings(
    found: &mut Vec<String>,
    client: &Client,
    report: &Report,
    events: &[LoggedEvent],
) {
    use std::fmt::Write as _;

    let waiting = report.outbox.waiting.unwrap_or(0);
    let rejected = report.outbox.rejected.unwrap_or(0);
    let sent = report.outbox.sent.unwrap_or(0);
    let none_arrived = sent == 0 && client.notes_pushed_total == 0;
    if rejected > 0 {
        let mut text = format!(
            "{rejected} note(s) broke a rule on that machine and moved to rejected/{}.",
            if none_arrived {
                ", and none was sent"
            } else {
                ""
            }
        );
        let rules = broken_rules(events);
        if !rules.is_empty() {
            let _ = write!(text, " The run log names the rule: {}.", rules.join(", "));
        }
        found.push(text);
    }
    if waiting > 0 {
        let mut text = format!("{waiting} note(s) wait in the outbox of that machine.");
        if let Some(reason) = last_push(events) {
            text.push(' ');
            text.push_str(&reason);
        }
        found.push(text);
    }
    let ignored = report.outbox.ignored.unwrap_or(0);
    if ignored > 0 {
        found.push(format!(
            "{ignored} entr(ies) in the outbox of that machine are not notes for brainmaker, so \
             it never sends them and never rejects them. A note is a file with a name that ends \
             in .md, directly in the outbox and not in a folder."
        ));
    }
    if waiting == 0
        && rejected == 0
        && ignored == 0
        && none_arrived
        && report.link.hook != Some(Presence::Absent)
    {
        found.push(format!(
            "No note was ever written on that machine: its outbox holds none, none was \
             rejected, and none was sent. {COWORK_HINT}"
        ));
    }
}

/// Says where the removal of a client stands: the order waits, the client
/// has it and did not obey, the removal stopped part-way, or brainmaker is
/// gone from that machine.
fn removal_finding(client: &Client, removal: &Removal, events: &[LoggedEvent]) -> String {
    use std::fmt::Write as _;

    if let Some(report) = &removal.report {
        return match report.outcome {
            removal::Outcome::Removed => {
                let mut text = format!(
                    "brainmaker removed itself from that machine: the client reported it at {}.",
                    report.received_at
                );
                if report.root == Some(removal::Root::Kept) {
                    text.push_str(
                        " Its root directory stays, with what brainmaker did not remove: the \
                         outbox when the order keeps it, a file that brainmaker did not write, \
                         or on Windows the program that ran.",
                    );
                }
                match (removal.outbox, report.notes_unsent) {
                    (_, None | Some(0)) => {}
                    (removal::Outbox::Keep, Some(notes)) => {
                        let _ = write!(
                            text,
                            " {notes} note(s) that were never sent stay in its outbox."
                        );
                    }
                    (removal::Outbox::Remove, Some(notes)) => {
                        let _ = write!(
                            text,
                            " {notes} note(s) that were never sent went with its outbox."
                        );
                    }
                }
                text
            }
            removal::Outcome::Failed => {
                failed_removal_finding(client.platform.as_deref(), &report.received_at)
            }
        };
    }

    let Some(served_at) = &removal.served_at else {
        return format!(
            "A removal order waits for this client since {}. The client asked for no content \
             since then, so it does not have the order. A client that the issuer no longer \
             accepts never receives it.",
            removal.ordered_at
        );
    };
    let mut text = format!(
        "The server gave the removal order to this client at {served_at}, and the client \
         reported no removal."
    );
    let too_old = client
        .brainmaker_version
        .as_deref()
        .is_some_and(|named| version::is_newer(FIRST_VERSION_WITH_REMOVAL, named));
    // The newest line of the run log that an answer with the order left.
    let refusal = events.iter().find(|event| {
        matches!(event.code, Code::ContentUnreachable | Code::ContentFailed)
            && event.status == Some(removal::GONE)
    });
    if too_old {
        let _ = write!(
            text,
            " It runs brainmaker {}, and removal orders came with \
             {FIRST_VERSION_WITH_REMOVAL}. It keeps its content until it updates, and it obeys \
             the order at the first sync after that.",
            remote::printable(client.brainmaker_version.as_deref().unwrap_or("-"))
        );
    } else {
        match refusal.and_then(|event| event.cause) {
            Some(Cause::Signature) => {
                let mut advice = String::from(
                    " Its run log says that no removal key of that build signed the order. The \
                     order stays, and the client obeys it at the first sync after its brainmaker \
                     is a build that holds the key.",
                );
                match client.platform.as_deref() {
                    Some(name) if name.starts_with("darwin-") => advice.push_str(
                        " On a Mac with the hourly agent that happens by itself after the next \
                         release. When that is not possible, someone must run brainmaker \
                         uninstall there.",
                    ),
                    Some(_) => advice.push_str(
                        " On any other machine someone must run brainmaker self-update there. \
                         When that is not possible, someone must run brainmaker uninstall there.",
                    ),
                    None => advice.push_str(
                        " On a Mac with the hourly agent that happens by itself after the next \
                         release; on any other machine someone must run brainmaker self-update \
                         there. When that is not possible, someone must run brainmaker uninstall \
                         there.",
                    ),
                }
                text.push_str(&advice);
            }
            Some(Cause::Http) => text.push_str(
                " Its run log says that it read the answer as a failed content check, as a \
                 build with no removal order does.",
            ),
            Some(_) => text.push_str(
                " Its run log says that it refused the order: the order names another client, \
                 or it has a shape that this build does not know.",
            ),
            None => text.push_str(
                " The removal can be running now, or the report did not arrive. Look at the \
                 run log below, and at the next sync of the client.",
            ),
        }
    }
    text
}

/// Names what happens after a removal that stopped part-way, by platform.
fn failed_removal_finding(platform: Option<&str>, received_at: &str) -> String {
    let mut text = format!(
        "The client obeyed the removal order, and the removal stopped part-way: it \
         reported the failure at {received_at}. Files of brainmaker can remain on that machine"
    );
    match platform {
        Some(name) if name.starts_with("darwin-") => text.push_str(
            ". On a Mac the hourly agent tries again while the program copy is there. \
             Do not revoke the client at the issuer before it reports the removal, \
             because a client that the issuer refuses never receives the order.",
        ),
        Some(_) => text.push_str(
            ", and nothing there runs sync again once the hook is gone, so someone \
             must run brainmaker sync or brainmaker uninstall on that machine.",
        ),
        None => text.push_str(
            ". On a Mac the hourly agent tries again while the program copy is there, \
             so do not revoke the client before it reports the removal; on any other \
             system nothing there runs sync again once the hook is gone, so someone \
             must run brainmaker sync or brainmaker uninstall on that machine.",
        ),
    }
    text
}

/// Each rule that the run log names for a rejected note, with its count:
/// `kind (2)`.
fn broken_rules(events: &[LoggedEvent]) -> Vec<String> {
    let mut by_rule: BTreeMap<Rule, u64> = BTreeMap::new();
    for event in events {
        if let (Code::PushRejected, Some(rule)) = (event.code, event.rule) {
            let count = by_rule.entry(rule).or_default();
            *count = count.saturating_add(event.count.unwrap_or(1));
        }
    }
    by_rule
        .into_iter()
        .map(|(rule, count)| format!("{} ({count})", word(&rule)))
        .collect()
}

/// What the newest push line of the run log says about notes that wait.
fn last_push(events: &[LoggedEvent]) -> Option<String> {
    let event = events.iter().find(|event| {
        matches!(
            event.code,
            Code::PushStopped | Code::PushSettling | Code::PushSent | Code::PushFailed
        )
    })?;
    match event.code {
        Code::PushStopped => Some(format!(
            "The last push stopped: {}.",
            match (event.cause, event.status) {
                (Some(Cause::Scope), _) =>
                    "the issuer does not grant this client the scope outbox:write".to_string(),
                (Some(Cause::Credentials), _) =>
                    "the issuer refused the client credentials".to_string(),
                (Some(Cause::Unreachable), _) =>
                    "the server or the issuer did not answer".to_string(),
                (Some(Cause::Http), Some(403)) =>
                    "the server or the issuer answered HTTP 403. The server does so for a client \
                     with no operator and for a retired one"
                        .to_string(),
                (Some(Cause::Http), Some(404)) =>
                    "the server or the issuer answered HTTP 404. The server does so when it has \
                     no outbox route"
                        .to_string(),
                (Some(Cause::Http), Some(429)) =>
                    "the server or the issuer limits the requests of this client (HTTP 429)"
                        .to_string(),
                (Some(Cause::Http), Some(status)) => {
                    format!("the server or the issuer answered HTTP {status}")
                }
                (Some(Cause::Other), _) =>
                    "the push failed for a reason that the run log does not detail; brainmaker \
                     push on that machine prints it"
                        .to_string(),
                _ => "the run log names no cause".to_string(),
            }
        )),
        Code::PushSettling => Some(
            "They changed less than a minute before the last run, so push left them for the \
             next run."
                .to_string(),
        ),
        Code::PushFailed => Some("The last push failed on that machine.".to_string()),
        _ => None,
    }
}

/// Formats an optional value from a report as a word, or `-`.
pub(super) fn named<T: Serialize>(value: Option<&T>) -> String {
    value.map_or_else(|| "-".to_string(), word)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::admin::fixtures::{
        GABRIELE, client, healthy, logged, removal_found, removal_of_gabriele, with, with_notes,
    };
    use serde_json::json;

    /// The fleet row of one client of gabriele: the version that it named at
    /// its last sync, and the notes of it that the server holds.
    fn seen(version: Option<&str>, notes: u64) -> Client {
        let mut row = client(
            GABRIELE,
            Some("gabriele"),
            false,
            Some("2026-10-05T10:00:03+02:00"),
        );
        row["brainmaker_version"] = json!(version);
        row["notes_pushed_total"] = json!(notes);
        serde_json::from_value(row).unwrap()
    }

    /// The time of the fleet view that makes the clients of these tests
    /// current.
    const NOW: &str = "2026-10-05T10:00:05+02:00";

    /// The findings for one client, its report, and its run log, at `at`.
    fn found_at(
        client: &Client,
        report: Option<serde_json::Value>,
        events: Vec<serde_json::Value>,
        at: &str,
    ) -> Vec<String> {
        let report: Option<Report> = report.map(|report| serde_json::from_value(report).unwrap());
        let events: Vec<LoggedEvent> = events
            .into_iter()
            .map(|event| serde_json::from_value(event).unwrap())
            .collect();
        findings(client, None, report.as_ref(), &events, at)
    }

    /// The findings for one client, its report, and its run log, at NOW.
    fn found(
        client: &Client,
        report: Option<serde_json::Value>,
        events: Vec<serde_json::Value>,
    ) -> Vec<String> {
        found_at(client, report, events, NOW)
    }

    /// The fleet row of one client of operator-one: the version that it named
    /// at its last sync, whether it is retired, and when it last synced. The
    /// server holds three of its notes.
    fn seen_by_operator_one(version: Option<&str>, retired: bool, last_seen_at: &str) -> Client {
        let mut row = client(
            "brainmaker-sync-operator-one",
            Some("operator-one"),
            retired,
            Some(last_seen_at),
        );
        row["brainmaker_version"] = json!(version);
        row["notes_pushed_total"] = json!(3);
        serde_json::from_value(row).unwrap()
    }

    #[test]
    fn the_diagnosis_says_where_a_removal_stands() {
        // The order waits: the client did not ask for content since.
        let waits = removal_found(
            "0.1.10",
            removal_of_gabriele("keep", None, None),
            Vec::new(),
        );
        assert!(waits.contains("A removal order waits"), "{waits}");
        assert!(waits.contains("2026-10-06T12:00:00+02:00"), "{waits}");

        // The client has the order, and it is too old to know one.
        let served = Some("2026-10-06T12:05:00+02:00");
        let old = removal_found(
            "0.1.9",
            removal_of_gabriele("keep", served, None),
            Vec::new(),
        );
        assert!(old.contains("reported no removal"), "{old}");
        assert!(old.contains("runs brainmaker 0.1.9"), "{old}");
        assert!(old.contains("came with 0.1.10"), "{old}");

        // The client knows orders, and no key of its build signed this one.
        let mut refused = logged(4, "sync", "content.unreachable");
        refused["cause"] = json!("signature");
        refused["status"] = json!(410);
        let untrusted = removal_found(
            "0.1.10",
            removal_of_gabriele("keep", served, None),
            vec![refused.clone()],
        );
        assert!(
            untrusted.contains("no removal key of that build"),
            "{untrusted}"
        );
        assert!(untrusted.contains("The order stays"), "{untrusted}");
        assert!(
            untrusted.contains("On a Mac with the hourly agent"),
            "{untrusted}"
        );
        assert!(untrusted.contains("after the next release"), "{untrusted}");
        assert!(
            untrusted.contains("brainmaker uninstall there"),
            "{untrusted}"
        );

        // It refused the order for another reason.
        refused["cause"] = json!("other");
        let other = removal_found(
            "0.1.10",
            removal_of_gabriele("keep", served, None),
            vec![refused],
        );
        assert!(other.contains("names another client"), "{other}");

        // No line of the run log says why.
        let silent = removal_found(
            "0.1.10",
            removal_of_gabriele("keep", served, None),
            Vec::new(),
        );
        assert!(silent.contains("can be running now"), "{silent}");
    }

    #[test]
    fn the_signature_refusal_names_the_way_out_by_platform() {
        let refusal_for = |platform: Option<&str>| {
            let mut row = client(
                "brainmaker-sync-operator-one",
                Some("operator-one"),
                true,
                Some("2026-10-06T12:05:00+02:00"),
            );
            row["brainmaker_version"] = json!("0.1.10");
            row["platform"] = json!(platform);
            let client: Client = serde_json::from_value(row).unwrap();
            let removal: Removal = serde_json::from_value(removal_of_gabriele(
                "keep",
                Some("2026-10-06T12:05:00+02:00"),
                None,
            ))
            .unwrap();
            let mut refused = logged(4, "sync", "content.unreachable");
            refused["cause"] = json!("signature");
            refused["status"] = json!(410);
            let events: Vec<LoggedEvent> = vec![serde_json::from_value(refused).unwrap()];
            let mut report = healthy();
            report["link"]["hook"] = json!("absent");
            let report: Report = serde_json::from_value(report).unwrap();
            let found = findings(
                &client,
                Some(&removal),
                Some(&report),
                &events,
                "2026-10-06T12:10:00+02:00",
            );
            assert_eq!(found.len(), 2, "{found:?}");
            found[1].clone()
        };

        let mac = refusal_for(Some("darwin-arm64"));
        assert!(mac.contains("On a Mac with the hourly agent"), "{mac}");
        assert!(mac.contains("after the next release"), "{mac}");
        assert!(mac.contains("brainmaker uninstall there"), "{mac}");

        let other = refusal_for(Some("linux-x86_64"));
        assert!(other.contains("brainmaker self-update there"), "{other}");
        assert!(other.contains("brainmaker uninstall there"), "{other}");
        assert!(!other.contains("On a Mac"), "{other}");

        let unknown = refusal_for(None);
        assert!(
            unknown.contains("On a Mac with the hourly agent"),
            "{unknown}"
        );
        assert!(
            unknown.contains("brainmaker self-update there"),
            "{unknown}"
        );
        assert!(unknown.contains("brainmaker uninstall there"), "{unknown}");
    }

    #[test]
    fn the_diagnosis_says_what_a_removal_did() {
        let served = Some("2026-10-06T12:05:00+02:00");
        let report = |outcome: &str, root: Option<&str>, notes: Option<u64>| {
            json!({
                "received_at": "2026-10-06T12:05:01+02:00",
                "outcome": outcome,
                "root": root,
                "notes_unsent": notes,
            })
        };

        let gone = removal_found(
            "0.1.10",
            removal_of_gabriele(
                "remove",
                served,
                Some(&report("removed", Some("removed"), Some(0))),
            ),
            Vec::new(),
        );
        assert_eq!(
            gone,
            "brainmaker removed itself from that machine: the client reported it at \
             2026-10-06T12:05:01+02:00."
        );

        let kept = removal_found(
            "0.1.10",
            removal_of_gabriele(
                "keep",
                served,
                Some(&report("removed", Some("kept"), Some(2))),
            ),
            Vec::new(),
        );
        assert!(kept.contains("Its root directory stays"), "{kept}");
        assert!(
            kept.contains("2 note(s) that were never sent stay"),
            "{kept}"
        );

        let taken = removal_found(
            "0.1.10",
            removal_of_gabriele(
                "remove",
                served,
                Some(&report("removed", Some("removed"), Some(3))),
            ),
            Vec::new(),
        );
        assert!(
            taken.contains("3 note(s) that were never sent went with"),
            "{taken}"
        );

        let failed = removal_found(
            "0.1.10",
            removal_of_gabriele("keep", served, Some(&report("failed", None, None))),
            Vec::new(),
        );
        assert!(failed.contains("stopped part-way"), "{failed}");
        assert!(
            failed.contains("Files of brainmaker can remain"),
            "{failed}"
        );
    }

    #[test]
    fn a_failed_removal_says_who_tries_again() {
        let served = Some("2026-10-06T12:05:00+02:00");
        let report = json!({
            "received_at": "2026-10-06T12:05:01+02:00",
            "outcome": "failed",
            "root": null,
            "notes_unsent": null,
        });
        let failed_for = |platform: Option<&str>| {
            let mut row = client(
                "brainmaker-sync-operator-one",
                Some("operator-one"),
                true,
                Some("2026-10-06T12:05:00+02:00"),
            );
            row["brainmaker_version"] = json!("0.1.10");
            row["platform"] = json!(platform);
            let client: Client = serde_json::from_value(row).unwrap();
            let removal: Removal = serde_json::from_value(json!({
                "ordered_at": "2026-10-06T12:00:00+02:00",
                "ordered_by": "brainmaker-admin-example",
                "outbox": "keep",
                "served_at": served,
                "report": report,
            }))
            .unwrap();
            let found = findings(
                &client,
                Some(&removal),
                None,
                &[],
                "2026-10-06T12:10:00+02:00",
            );
            assert_eq!(found.len(), 2, "{found:?}");
            found[1].clone()
        };

        let mac = failed_for(Some("darwin-arm64"));
        assert!(mac.contains("hourly agent"), "{mac}");
        assert!(mac.contains("Do not revoke"), "{mac}");
        assert!(!mac.contains("nothing there runs sync again"), "{mac}");

        let linux = failed_for(Some("linux-x86_64"));
        assert!(linux.contains("nothing there runs sync again"), "{linux}");
        assert!(linux.contains("brainmaker sync"), "{linux}");
        assert!(linux.contains("brainmaker uninstall"), "{linux}");
        assert!(!linux.contains("hourly agent"), "{linux}");

        let unknown = failed_for(None);
        assert!(unknown.contains("hourly agent"), "{unknown}");
        assert!(unknown.contains("do not revoke"), "{unknown}");
        assert!(
            unknown.contains("nothing there runs sync again"),
            "{unknown}"
        );
    }

    // The four causes of the operators who synced and sent no note. Each one
    // was local to the machine, and the admin could not see it.

    #[test]
    fn the_diagnosis_names_a_client_that_is_too_old_to_send_notes() {
        // A client older than this report sends none, so the version comes
        // from what the server saw at its last sync.
        let named = found(&seen(Some("0.1.7"), 0), None, Vec::new());
        assert_eq!(named.len(), 1, "{named:?}");
        assert!(named[0].contains("runs brainmaker 0.1.7"), "{named:?}");
        assert!(named[0].contains("has no push"), "{named:?}");
        assert!(named[0].contains("came with 0.1.8"), "{named:?}");

        // 0.1.8 has push and no report: the finding says what is known.
        let named = found(&seen(Some("0.1.8"), 0), None, Vec::new());
        assert_eq!(named.len(), 1, "{named:?}");
        assert!(named[0].contains("holds no report"), "{named:?}");
        assert!(named[0].contains("named brainmaker 0.1.8"), "{named:?}");
        assert!(!named[0].contains("has no push"), "{named:?}");
    }

    #[test]
    fn the_diagnosis_names_a_missing_link_to_claude() {
        let mut report = with_notes(0, 0, 0);
        report["link"] =
            json!({ "hook": "absent", "block": "absent", "skills": 0, "agent": "present" });
        let events = vec![logged(1, "sync", "content.up_to_date")];

        let named = found(
            &seen(Some(selfupdate::CURRENT_VERSION), 0),
            Some(report),
            events,
        );

        assert_eq!(named.len(), 1, "{named:?}");
        assert!(named[0].contains("SessionStart hook"), "{named:?}");
        assert!(
            named[0].contains("is not in the Claude settings"),
            "{named:?}"
        );
        assert!(named[0].contains("Run link"), "{named:?}");
        // Cowork runs no hook, so the finding says what to check there.
        assert!(named[0].ends_with(COWORK_HINT), "{named:?}");
    }

    #[test]
    fn the_diagnosis_says_when_the_report_is_older_than_the_syncs() {
        // The client synced on 5 October, and its last report is of 1 October.
        let mut old = healthy();
        old["received_at"] = json!("2026-10-01T09:00:00+02:00");
        let named = found(
            &seen(Some(selfupdate::CURRENT_VERSION), 3),
            Some(old),
            Vec::new(),
        );
        assert_eq!(named.len(), 1, "{named:?}");
        assert!(
            named[0].contains("is from 2026-10-01T09:00:00+02:00"),
            "{named:?}"
        );
        assert!(named[0].contains("can be old"), "{named:?}");

        // A report of the same day is not behind.
        let mut fresh = healthy();
        fresh["received_at"] = json!("2026-10-04T12:00:00+02:00");
        let named = found(
            &seen(Some(selfupdate::CURRENT_VERSION), 3),
            Some(fresh),
            Vec::new(),
        );
        assert!(named.is_empty(), "{named:?}");
    }

    #[test]
    fn the_diagnosis_names_notes_that_all_broke_a_rule() {
        let events = vec![
            with(
                with(logged(3, "sync", "push.rejected"), "rule", json!("kind")),
                "count",
                json!(1),
            ),
            logged(2, "sync", "content.up_to_date"),
            with(
                with(
                    logged(1, "sync", "push.rejected"),
                    "rule",
                    json!("frontmatter"),
                ),
                "count",
                json!(5),
            ),
            with(
                with(logged(0, "push", "push.rejected"), "rule", json!("kind")),
                "count",
                json!(8),
            ),
        ];

        let named = found(
            &seen(Some(selfupdate::CURRENT_VERSION), 0),
            Some(with_notes(0, 14, 0)),
            events,
        );

        assert_eq!(named.len(), 1, "{named:?}");
        assert!(named[0].contains("14 note(s) broke a rule"), "{named:?}");
        assert!(named[0].contains("moved to rejected/"), "{named:?}");
        assert!(named[0].contains("none was sent"), "{named:?}");
        assert!(named[0].contains("frontmatter (5), kind (9)"), "{named:?}");
    }

    #[test]
    fn the_diagnosis_names_an_outbox_that_never_held_a_note() {
        let named = found(
            &seen(Some(selfupdate::CURRENT_VERSION), 0),
            Some(with_notes(0, 0, 0)),
            vec![logged(1, "sync", "content.up_to_date")],
        );
        assert_eq!(named.len(), 1, "{named:?}");
        assert!(named[0].contains("No note was ever written"), "{named:?}");
        // The hook is there, and still no note: the finding names Cowork,
        // where the hook does not run and the project must carry the rule.
        assert!(named[0].ends_with(COWORK_HINT), "{named:?}");
        assert!(
            named[0].contains("instructions of the project"),
            "{named:?}"
        );
    }

    #[test]
    fn the_diagnosis_names_entries_in_the_outbox_that_are_not_notes() {
        // Nothing waits, nothing was rejected, nothing was sent: but two
        // entries are there, so "no note was ever written" would be wrong.
        let mut report = with_notes(0, 0, 0);
        report["outbox"]["ignored"] = json!(2);
        let named = found(
            &seen(Some(selfupdate::CURRENT_VERSION), 0),
            Some(report),
            vec![logged(1, "sync", "content.up_to_date")],
        );
        assert_eq!(named.len(), 1, "{named:?}");
        assert!(
            named[0].starts_with("2 entr(ies) in the outbox of that machine are not notes"),
            "{named:?}"
        );
        assert!(named[0].contains("ends in .md"), "{named:?}");

        // A report from before the count, or a count that the server did not
        // store, reads as no entry.
        let mut report = with_notes(0, 0, 0);
        report["outbox"].as_object_mut().unwrap().remove("ignored");
        let named = found(
            &seen(Some(selfupdate::CURRENT_VERSION), 0),
            Some(report),
            Vec::new(),
        );
        assert_eq!(named.len(), 1, "{named:?}");
        assert!(named[0].contains("No note was ever written"), "{named:?}");
    }

    #[test]
    fn a_client_whose_notes_arrive_has_no_finding() {
        let named = found(
            &seen(Some(selfupdate::CURRENT_VERSION), 3),
            Some(healthy()),
            Vec::new(),
        );
        assert!(named.is_empty(), "{named:?}");
        // The server holds its notes, though the laptop keeps no sent copy.
        let named = found(
            &seen(Some(selfupdate::CURRENT_VERSION), 3),
            Some(with_notes(0, 0, 0)),
            Vec::new(),
        );
        assert!(named.is_empty(), "{named:?}");
    }

    #[test]
    fn the_diagnosis_names_why_notes_wait() {
        let stopped = |cause: &str, status: serde_json::Value| {
            with(
                with(logged(2, "sync", "push.stopped"), "cause", json!(cause)),
                "status",
                status,
            )
        };
        for (event, needle) in [
            (
                stopped("scope", json!(null)),
                "does not grant this client the scope outbox:write",
            ),
            (
                stopped("http", json!(403)),
                "the server or the issuer answered HTTP 403",
            ),
            (
                stopped("http", json!(404)),
                "the server or the issuer answered HTTP 404. The server does so when it has no \
                 outbox route",
            ),
            (
                stopped("http", json!(429)),
                "the server or the issuer limits the requests",
            ),
            (
                stopped("http", json!(502)),
                "the server or the issuer answered HTTP 502",
            ),
            (
                stopped("other", json!(null)),
                "brainmaker push on that machine prints it",
            ),
            (stopped("unreachable", json!(null)), "did not answer"),
            (
                stopped("credentials", json!(401)),
                "refused the client credentials",
            ),
            (
                with(logged(2, "sync", "push.settling"), "count", json!(2)),
                "less than a minute",
            ),
            (logged(2, "push", "push.failed"), "failed on that machine"),
        ] {
            // An older line of another push does not hide the newest one.
            let events = vec![event, stopped("http", json!(500))];
            let named = found(
                &seen(Some(selfupdate::CURRENT_VERSION), 3),
                Some(with_notes(2, 0, 3)),
                events,
            );
            assert_eq!(named.len(), 1, "{named:?}");
            assert!(
                named[0].starts_with("2 note(s) wait in the outbox"),
                "{named:?}"
            );
            assert!(named[0].contains(needle), "{needle}: {named:?}");
        }
    }

    #[test]
    fn the_diagnosis_names_what_the_registry_and_the_versions_show() {
        let mut unregistered = client(GABRIELE, None, false, Some("2026-10-05T10:00:03+02:00"));
        unregistered["notes_pushed_total"] = json!(3);
        let unregistered: Client = serde_json::from_value(unregistered).unwrap();
        let named = found(&unregistered, Some(healthy()), Vec::new());
        assert_eq!(named.len(), 1, "{named:?}");
        assert!(named[0].contains("names no operator"), "{named:?}");

        let retired: Client =
            serde_json::from_value(client(GABRIELE, Some("gabriele"), true, None)).unwrap();
        let named = found(&retired, None, Vec::new());
        assert!(named[0].contains("retired"), "{named:?}");
        assert!(named[1].contains("never saw this client sync"), "{named:?}");

        // A client that reports an older version, with no agent to update it.
        let mut old = healthy();
        old["version"] = json!("0.0.1");
        old["link"]["agent"] = json!("none");
        old["events_dropped"] = json!(2);
        let named = found(&seen(Some("0.0.1"), 3), Some(old), Vec::new());
        assert_eq!(named.len(), 2, "{named:?}");
        assert!(named[0].contains("runs brainmaker 0.0.1"), "{named:?}");
        assert!(named[0].contains("no hourly agent"), "{named:?}");
        assert!(named[1].contains("did not know 2 line(s)"), "{named:?}");

        let mut unreadable = healthy();
        unreadable["link"]["hook"] = json!("unknown");
        let named = found(&seen(None, 3), Some(unreadable), Vec::new());
        assert!(
            named[0].contains("could not read the Claude settings"),
            "{named:?}"
        );
    }

    #[test]
    fn a_client_that_stopped_syncing_is_named_first() {
        let client = seen_by_operator_one(
            Some(selfupdate::CURRENT_VERSION),
            false,
            "2026-10-05T10:00:03+02:00",
        );
        let mut report = healthy();
        report["link"]["hook"] = json!("absent");
        // The two times carry different offsets: 8 days and one second apart.
        let named = found_at(
            &client,
            Some(report),
            Vec::new(),
            "2026-10-13T09:00:04+01:00",
        );
        assert_eq!(named.len(), 2, "{named:?}");
        assert!(
            named[0].starts_with(concat!(
                "This client last synced at 2026-10-05T10:00:03+02:00, 8 days before this ",
                "answer of the server. The machine can be off, its Claude hook or its hourly ",
                "agent can be gone, or the issuer can refuse its credential. Everything below ",
                "is as old as that."
            )),
            "{named:?}"
        );
        assert!(named[1].contains("SessionStart hook"), "{named:?}");
    }

    #[test]
    fn a_silent_client_with_no_report_is_not_called_too_old() {
        let client = seen_by_operator_one(
            Some(selfupdate::CURRENT_VERSION),
            false,
            "2026-10-05T10:00:03+02:00",
        );
        let named = found_at(&client, None, Vec::new(), "2026-10-13T09:00:04+01:00");
        assert_eq!(named.len(), 2, "{named:?}");
        assert!(named[0].contains("last synced at"), "{named:?}");
        assert!(
            named[1].contains(concat!(
                "The server holds no report from this client. A server deletes a report 30 ",
                "days after it came, unless its operator chose another time, so an old one ",
                "can be gone. Run sync on that machine to get a new one."
            )),
            "{named:?}"
        );
        assert!(
            !named
                .iter()
                .any(|finding| finding.contains("too old for reports")),
            "{named:?}"
        );

        // A version without push still gets the finding that names it first.
        let old = seen_by_operator_one(Some("0.1.7"), false, "2026-10-05T10:00:03+02:00");
        let named = found_at(&old, None, Vec::new(), "2026-10-13T09:00:04+01:00");
        assert_eq!(named.len(), 2, "{named:?}");
        assert!(named[0].contains("last synced at"), "{named:?}");
        assert!(named[1].contains("has no push"), "{named:?}");
        assert!(!named[1].contains("deletes a report"), "{named:?}");
    }

    #[test]
    fn a_retired_client_is_never_called_silent() {
        let client = seen_by_operator_one(
            Some(selfupdate::CURRENT_VERSION),
            true,
            "2026-10-05T10:00:03+02:00",
        );
        let named = found_at(
            &client,
            Some(healthy()),
            Vec::new(),
            "2026-10-13T09:00:04+01:00",
        );
        assert_eq!(named.len(), 1, "{named:?}");
        assert!(named[0].contains("retired"), "{named:?}");
        assert!(
            !named
                .iter()
                .any(|finding| finding.contains("last synced at")),
            "{named:?}"
        );

        let named = found_at(&client, None, Vec::new(), "2026-10-13T09:00:04+01:00");
        assert!(
            !named
                .iter()
                .any(|finding| finding.contains("last synced at")),
            "{named:?}"
        );
        assert!(
            !named
                .iter()
                .any(|finding| finding.contains("deletes a report")),
            "{named:?}"
        );
    }

    #[test]
    fn a_client_is_silent_only_after_seven_days() {
        let client = seen_by_operator_one(
            Some(selfupdate::CURRENT_VERSION),
            false,
            "2026-10-05T10:00:03+02:00",
        );
        // Exactly 7 days later, with another offset: no finding.
        let named = found_at(
            &client,
            Some(healthy()),
            Vec::new(),
            "2026-10-12T09:00:03+01:00",
        );
        assert!(named.is_empty(), "{named:?}");

        // One second more: the client stopped syncing.
        let named = found_at(
            &client,
            Some(healthy()),
            Vec::new(),
            "2026-10-12T09:00:04+01:00",
        );
        assert_eq!(named.len(), 1, "{named:?}");
        assert!(named[0].contains("7 days before this answer"), "{named:?}");
    }
}
