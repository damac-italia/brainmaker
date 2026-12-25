// SPDX-License-Identifier: GPL-3.0-or-later

//! Plans the retirement of clients, asks for confirmation, and signs and
//! stores one removal order for each client that gets one.

use crate::config::Config;
use crate::remote::{self, RemoteError};
use crate::removal;
use crate::version;

use super::fleet::{Selector, selected};
use super::removal_view::{Removal, checked_removal, removal_of};
use super::rules::check_client_id;
use super::{AdminError, MAX_REPORT_BYTES};

/// The first version of this program that obeys a removal order. An older
/// client reads the answer that carries the order as a failed content check,
/// and keeps what it holds.
pub(super) const FIRST_VERSION_WITH_REMOVAL: &str = "0.1.10";

/// One client that `admin retire` gives a removal order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Retiring {
    pub client_id: String,
    pub operator: Option<String>,
    pub last_sync_at: Option<String>,
    pub brainmaker_version: Option<String>,
    pub platform: Option<String>,
    /// True when the last sync named a version older than the first one with
    /// removal orders. Such a client obeys after it updates.
    pub too_old: bool,
}

/// One client that already holds a removal order. It gets no second one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ordered {
    pub client_id: String,
    pub stored_at: String,
    pub outbox: removal::Outbox,
}

/// What `admin retire` is about to do.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RetirePlan {
    /// The clients that get a removal order.
    pub targets: Vec<Retiring>,
    /// The clients that already hold one. They get no second one.
    pub ordered: Vec<Ordered>,
}

/// Finds the clients that `selector` names, and sorts them into the ones
/// that get a removal order and the ones that already hold one.
///
/// An operator names every client of that person: one order names one client,
/// and a person who left must keep none.
pub fn retire_plan(config: &Config, selector: &Selector) -> Result<RetirePlan, AdminError> {
    let mut plan = RetirePlan::default();
    for client in selected(config, selector)?.clients {
        // Only a retired client can hold an order, so the others cost no
        // request.
        let held = if client.retired {
            removal_of(config, &client.id)?
        } else {
            None
        };
        match held {
            Some(removal) => plan.ordered.push(Ordered {
                client_id: client.id,
                stored_at: removal.ordered_at,
                outbox: removal.outbox,
            }),
            None => plan.targets.push(Retiring {
                too_old: client
                    .brainmaker_version
                    .as_deref()
                    .is_some_and(|named| version::is_newer(FIRST_VERSION_WITH_REMOVAL, named)),
                client_id: client.id,
                operator: client.operator,
                last_sync_at: client.last_seen_at,
                brainmaker_version: client.brainmaker_version,
                platform: client.platform,
            }),
        }
    }
    Ok(plan)
}

/// The question that `admin retire` asks before it stores an order. Every
/// value from the server loses its control characters.
pub fn retire_question(plan: &RetirePlan, outbox: removal::Outbox) -> String {
    use std::fmt::Write as _;

    let value = |text: &Option<String>| {
        text.as_deref()
            .map_or_else(|| "-".to_string(), remote::printable)
    };
    let mut text = String::from("This takes brainmaker off the machine of each client below:\n\n");
    for target in &plan.targets {
        let _ = writeln!(
            text,
            "  - {}  {}  last sync {}  version {}  {}",
            target.client_id,
            target.operator.as_deref().unwrap_or("unregistered"),
            value(&target.last_sync_at),
            value(&target.brainmaker_version),
            value(&target.platform)
        );
    }
    text.push_str(
        "\nThe server retires each client, and gives it no content from now on. At its next\n\
         sync, each client removes the content, the sealed settings, the program copy, and\n\
         what link wrote into ~/.claude.\n",
    );
    text.push_str(match outbox {
        removal::Outbox::Keep => "The outbox on that machine stays, with every note in it.\n",
        removal::Outbox::Remove => {
            "The outbox on that machine goes too, with every note in it, sent or not.\n"
        }
    });
    if plan.targets.iter().any(|target| target.too_old) {
        let _ = writeln!(
            text,
            "A client that runs a version older than {FIRST_VERSION_WITH_REMOVAL} does not know \
             removal orders. It keeps\nits content until it updates, and obeys at the first \
             sync after that."
        );
    }
    let _ = write!(
        text,
        "This has no way back: a client that received an order is never restored, and a\n\
         person who comes back gets a new client.\n\nRetire {} client(s)? [y/N] ",
        plan.targets.len()
    );
    text
}

impl RetirePlan {
    /// The lines that `admin retire` prints after it stored the orders: one
    /// for each client too old to know removal orders, and how to read where
    /// each removal stands. Every value from the server loses its control
    /// characters.
    pub fn closing_lines(&self) -> Vec<String> {
        let mut lines = Vec::new();
        for target in &self.targets {
            if target.too_old {
                lines.push(format!(
                    "{} runs brainmaker {}, and removal orders came with \
                     {FIRST_VERSION_WITH_REMOVAL}. It keeps its content until it updates, and \
                     obeys at the first sync after that.",
                    target.client_id,
                    remote::printable(target.brainmaker_version.as_deref().unwrap_or("-"))
                ));
            }
        }
        if self.targets.iter().any(|target| !target.too_old) {
            lines.push(
                "Each client removes brainmaker at its next sync. Read where each removal \
                 stands with admin diagnose."
                    .to_string(),
            );
        } else {
            lines.push("Read where each removal stands with admin diagnose.".to_string());
        }
        lines
    }
}

/// Signs one removal order for each target, and stores it on the server.
/// Returns what the server stored, in the order of the targets.
///
/// The run stops at the first order that the server does not take. The
/// orders before it are stored, and the next run finds them and skips them.
pub fn retire(
    config: &Config,
    signer: &removal::Signer,
    targets: &[Retiring],
    outbox: removal::Outbox,
    log: &dyn Fn(&str),
) -> Result<Vec<Removal>, AdminError> {
    let mut stored = Vec::new();
    for target in targets {
        check_client_id(&target.client_id)?;
        let envelope = signer.order(&target.client_id, outbox)?;
        let body = serde_json::to_string(&envelope).map_err(AdminError::Order)?;
        let url = config.admin_removal_url(&target.client_id);
        let answer =
            remote::put_admin(config, &url, &body, MAX_REPORT_BYTES).map_err(with_removal_hint)?;
        let removal = checked_removal(&answer, &url, &target.client_id)?
            .ok_or(AdminError::OrderNotStored { url })?;
        log(&format!(
            "Stored the removal order for {}. The server retired the client, and gives it no \
             content.",
            target.client_id
        ));
        stored.push(removal);
    }
    Ok(stored)
}

/// Says that a server older than the removal order answers 404 too.
fn with_removal_hint(error: RemoteError) -> AdminError {
    if error.status() == Some(404) {
        return AdminError::OrderNotTaken(error);
    }
    error.into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::admin::fixtures::{client, fleet_body, removal_of_operator_one};
    use crate::admin::pull_outbox::hex;
    use crate::testutil::{Route, Server, temp_dir};
    use serde_json::json;
    use std::fs;
    use std::path::Path;

    /// Writes a new removal key under `dir` as `brainmaker-sign keygen` does,
    /// makes this thread trust it, and loads it.
    fn removal_signer(dir: &Path) -> removal::Signer {
        use ring::signature::{Ed25519KeyPair, KeyPair};

        let pkcs8 = Ed25519KeyPair::generate_pkcs8(&ring::rand::SystemRandom::new()).unwrap();
        let pair = Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).unwrap();
        let path = dir.join("removal-signing.key");
        fs::write(&path, hex(pkcs8.as_ref())).unwrap();
        crate::signature::trust_for_removal_in_this_test(&[hex(pair.public_key().as_ref())]);
        removal::Signer::load(&path).unwrap()
    }

    /// What the server answers when it stored an order.
    fn stored_removal(client_id: &str, outbox: &str) -> String {
        json!({
            "client_id": client_id,
            "removal": removal_of_operator_one(outbox, None, None),
        })
        .to_string()
    }

    /// A fleet of operator-one with three clients, and one client of operator-two:
    /// `a` works, `b` is retired and holds an order, `c` is retired with none.
    fn retire_server() -> Server {
        let mut a = client(
            "brainmaker-sync-a",
            Some("operator-one"),
            false,
            Some("2026-10-05T10:00:03+02:00"),
        );
        a["brainmaker_version"] = json!("0.1.9");
        let mut c = client("brainmaker-sync-c", Some("operator-one"), true, None);
        c["brainmaker_version"] = json!("0.1.10");
        Server::start(vec![
            Route::token("outbox:read", r#"{"access_token":"r"}"#),
            Route::get(
                "/admin/clients",
                fleet_body(&[
                    a,
                    client("brainmaker-sync-b", Some("operator-one"), true, None),
                    c,
                    client("brainmaker-sync-x", Some("operator-two"), false, None),
                ]),
            ),
            Route::get(
                "/admin/clients/brainmaker-sync-b/removal",
                json!({
                    "client_id": "brainmaker-sync-b",
                    "removal": removal_of_operator_one("keep", None, None),
                })
                .to_string(),
            ),
            Route::get(
                "/admin/clients/brainmaker-sync-c/removal",
                json!({ "client_id": "brainmaker-sync-c", "removal": null }).to_string(),
            ),
            Route::put(
                "/admin/clients/brainmaker-sync-a/removal",
                stored_removal("brainmaker-sync-a", "remove"),
            ),
            Route::put(
                "/admin/clients/brainmaker-sync-c/removal",
                stored_removal("brainmaker-sync-c", "remove"),
            ),
        ])
    }

    #[test]
    fn retire_plans_every_client_of_the_operator_that_holds_no_order() {
        let server = retire_server();
        let dir = temp_dir("admin-retire-plan");
        let config = Config::for_test_with_credentials(&dir, &server.base(), &server.base());

        let plan = retire_plan(&config, &Selector::Operator("operator-one".into())).unwrap();

        let ids: Vec<&str> = plan.targets.iter().map(|t| t.client_id.as_str()).collect();
        assert_eq!(ids, ["brainmaker-sync-a", "brainmaker-sync-c"]);
        assert!(
            plan.targets[0].too_old,
            "0.1.9 does not know removal orders"
        );
        assert!(!plan.targets[1].too_old);
        assert_eq!(
            plan.ordered,
            [Ordered {
                client_id: "brainmaker-sync-b".to_string(),
                stored_at: "2026-10-06T12:00:00+02:00".to_string(),
                outbox: removal::Outbox::Keep,
            }]
        );
        // The plan stores nothing, and asks for a removal only where a client
        // is retired.
        let asked: Vec<(String, String)> = server
            .received()
            .into_iter()
            .map(|r| (r.method, r.path))
            .collect();
        assert!(asked.iter().all(|(method, _)| method != "PUT"), "{asked:?}");
        assert!(
            !asked
                .iter()
                .any(|(_, path)| path == "/admin/clients/brainmaker-sync-a/removal"),
            "{asked:?}"
        );

        // One client by its ID, and the two errors of a selector that names
        // nobody.
        let plan = retire_plan(&config, &Selector::Client("brainmaker-sync-x".into())).unwrap();
        assert_eq!(plan.targets.len(), 1);
        assert_eq!(plan.targets[0].operator.as_deref(), Some("operator-two"));
        let error = retire_plan(&config, &Selector::Operator("nobody".into())).unwrap_err();
        assert!(error.to_string().contains("no client to nobody"), "{error}");
        assert!(retire_plan(&config, &Selector::Client("../admin".into())).is_err());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn retire_signs_one_order_for_each_client_and_stores_it() {
        let server = retire_server();
        let dir = temp_dir("admin-retire");
        let config = Config::for_test_with_credentials(&dir, &server.base(), &server.base());
        let signer = removal_signer(&dir);
        let plan = retire_plan(&config, &Selector::Operator("operator-one".into())).unwrap();

        let lines = std::cell::RefCell::new(Vec::new());
        let log = |line: &str| lines.borrow_mut().push(line.to_string());
        let stored = retire(
            &config,
            &signer,
            &plan.targets,
            removal::Outbox::Remove,
            &log,
        )
        .unwrap();

        assert_eq!(stored.len(), 2);
        assert_eq!(stored[0].outbox, removal::Outbox::Remove);
        assert_eq!(lines.borrow().len(), 2, "{:?}", lines.borrow());
        assert!(
            lines.borrow()[0].starts_with("Stored the removal order for brainmaker-sync-a."),
            "{:?}",
            lines.borrow()
        );

        // Each request carries an order for its own client, with the admin's
        // token, and each order is one that its client obeys.
        let puts: Vec<_> = server
            .received()
            .into_iter()
            .filter(|request| request.method == "PUT")
            .collect();
        assert_eq!(puts.len(), 2);
        for (request, client_id) in puts.iter().zip(["brainmaker-sync-a", "brainmaker-sync-c"]) {
            assert_eq!(request.path, format!("/admin/clients/{client_id}/removal"));
            assert_eq!(request.header("authorization"), Some("Bearer r"));
            let body: serde_json::Value = serde_json::from_slice(&request.body).unwrap();
            let mut keys: Vec<&String> = body.as_object().unwrap().keys().collect();
            keys.sort();
            assert_eq!(keys, ["payload", "signature"]);
            let payload: serde_json::Value =
                serde_json::from_str(body["payload"].as_str().unwrap()).unwrap();
            assert_eq!(payload["order"], "remove");
            assert_eq!(payload["client_id"], client_id);
            assert_eq!(payload["outbox"], "remove");
            crate::signature::verify_removal(
                body["payload"].as_str().unwrap().as_bytes(),
                body["signature"].as_str().unwrap(),
            )
            .unwrap();
        }
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn retire_stops_at_a_server_that_takes_no_order() {
        // A server older than the removal order: it has the fleet view, and no
        // route for an order.
        let server = Server::start(vec![
            Route::token("outbox:read", r#"{"access_token":"r"}"#),
            Route::get(
                "/admin/clients",
                fleet_body(&[client(
                    "brainmaker-sync-a",
                    Some("operator-one"),
                    false,
                    None,
                )]),
            ),
        ]);
        let dir = temp_dir("admin-retire-old-server");
        let config = Config::for_test_with_credentials(&dir, &server.base(), &server.base());
        let signer = removal_signer(&dir);
        let plan = retire_plan(&config, &Selector::Operator("operator-one".into())).unwrap();

        let error = retire(
            &config,
            &signer,
            &plan.targets,
            removal::Outbox::Keep,
            &|_| {},
        )
        .unwrap_err();
        let text = crate::cause::chain(&error);
        assert!(
            text.contains("did not take the removal order"),
            "got {text}"
        );
        assert!(text.contains("404"), "got {text}");

        // An answer for another client, or of another shape, is refused too.
        for body in [
            stored_removal("brainmaker-sync-x", "keep"),
            json!({ "client_id": "brainmaker-sync-a", "removal": null }).to_string(),
            json!({ "stored": true }).to_string(),
        ] {
            let server = Server::start(vec![
                Route::token("outbox:read", r#"{"access_token":"r"}"#),
                Route::put("/admin/clients/brainmaker-sync-a/removal", body.clone()),
            ]);
            let config = Config::for_test_with_credentials(&dir, &server.base(), &server.base());
            assert!(
                retire(
                    &config,
                    &signer,
                    &plan.targets,
                    removal::Outbox::Keep,
                    &|_| {}
                )
                .is_err(),
                "{body}"
            );
        }
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_retire_question_names_each_client_and_what_goes() {
        let target = |client_id: &str, version: &str, too_old: bool| Retiring {
            client_id: client_id.to_string(),
            operator: Some("operator-one".to_string()),
            last_sync_at: Some("2026-10-05T10:00:03+02:00".to_string()),
            brainmaker_version: Some(version.to_string()),
            platform: Some("darwin-arm64".to_string()),
            too_old,
        };
        let plan = RetirePlan {
            targets: vec![
                target("brainmaker-sync-a", "0.1.10", false),
                target("brainmaker-sync-c", "0.1.10", false),
            ],
            ordered: Vec::new(),
        };

        let text = retire_question(&plan, removal::Outbox::Keep);
        assert!(
            text.contains(
                "  - brainmaker-sync-a  operator-one  last sync 2026-10-05T10:00:03+02:00  version \
                 0.1.10  darwin-arm64\n"
            ),
            "{text}"
        );
        assert!(
            text.contains("  - brainmaker-sync-c  operator-one"),
            "{text}"
        );
        assert!(text.contains("The outbox on that machine stays"), "{text}");
        assert!(text.contains("never restored"), "{text}");
        assert!(!text.contains("older than"), "{text}");
        assert!(text.ends_with("Retire 2 client(s)? [y/N] "), "{text}");

        let old = RetirePlan {
            targets: vec![target("brainmaker-sync-a", "0.1.9", true)],
            ordered: Vec::new(),
        };
        let text = retire_question(&old, removal::Outbox::Remove);
        assert!(
            text.contains("The outbox on that machine goes too"),
            "{text}"
        );
        assert!(text.contains("older than 0.1.10"), "{text}");
        assert!(text.ends_with("Retire 1 client(s)? [y/N] "), "{text}");

        // A value from the server cannot move the cursor of the terminal.
        let mut odd = target("brainmaker-sync-a", "0.1.10\u{1b}[2J", false);
        odd.last_sync_at = None;
        let text = retire_question(
            &RetirePlan {
                targets: vec![odd],
                ordered: Vec::new(),
            },
            removal::Outbox::Keep,
        );
        assert!(!text.contains('\u{1b}'), "{text:?}");
        assert!(text.contains("last sync -"), "{text}");
    }

    #[test]
    fn the_closing_lines_name_each_client_that_is_too_old() {
        let target = |client_id: &str, version: &str, too_old: bool| Retiring {
            client_id: client_id.to_string(),
            operator: Some("operator-one".to_string()),
            last_sync_at: Some("2026-10-05T10:00:03+02:00".to_string()),
            brainmaker_version: Some(version.to_string()),
            platform: Some("darwin-arm64".to_string()),
            too_old,
        };
        let old_line = "brainmaker-sync-a runs brainmaker 0.1.9, and removal orders came with \
                        0.1.10. It keeps its content until it updates, and obeys at the first \
                        sync after that.";
        let each_line = "Each client removes brainmaker at its next sync. Read where each \
                         removal stands with admin diagnose.";
        let read_line = "Read where each removal stands with admin diagnose.";

        // One old and one current target: the old client gets its own line, and
        // the current one still removes brainmaker at its next sync.
        let mixed = RetirePlan {
            targets: vec![
                target("brainmaker-sync-a", "0.1.9", true),
                target("brainmaker-sync-b", "0.1.10", false),
            ],
            ordered: Vec::new(),
        };
        assert_eq!(mixed.closing_lines(), [old_line, each_line]);

        // Every target is too old: the line that promises removal at the next
        // sync would be wrong, so only the read line remains.
        let all_old = RetirePlan {
            targets: vec![target("brainmaker-sync-a", "0.1.9", true)],
            ordered: Vec::new(),
        };
        assert_eq!(all_old.closing_lines(), [old_line, read_line]);

        // No target is too old: only the existing line.
        let current = RetirePlan {
            targets: vec![target("brainmaker-sync-a", "0.1.10", false)],
            ordered: Vec::new(),
        };
        assert_eq!(current.closing_lines(), [each_line]);

        // A version from the server loses its control characters.
        let odd = RetirePlan {
            targets: vec![target("brainmaker-sync-a", "0.1.9\u{1b}[2J", true)],
            ordered: Vec::new(),
        };
        let lines = odd.closing_lines();
        assert!(!lines[0].contains('\u{1b}'), "{lines:?}");
        assert!(lines[0].contains("brainmaker 0.1.9[2J"), "{lines:?}");
    }
}
