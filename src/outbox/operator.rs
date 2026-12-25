// SPDX-License-Identifier: GPL-3.0-or-later

//! The operator file: asking the server which operator this client belongs
//! to, and reading the name back for Claude.

use std::fs;

use super::{OutboxError, is_slug, write_atomic};
use crate::config::Config;
use crate::files::FileContext;
use crate::remote;

/// Longest `domain`, and longest operator name.
pub const MAX_NAME_LEN: usize = 32;

/// What `whoami` changed in the `operator` file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Operator {
    /// The file names this operator.
    Named(String),
    /// The server names no operator, so the file is gone.
    Unnamed,
}

/// Asks the server which operator this client belongs to, and writes the
/// answer to the `operator` file: the name and one line feed, nothing else.
///
/// An answer of `null` deletes the file. Any failure leaves the file as it is,
/// so a server older than `whoami` changes nothing.
pub fn update_operator(config: &Config) -> Result<Operator, OutboxError> {
    let path = config.operator_file();
    if let Some(name) = remote::whoami(config)? {
        if !is_slug(&name, MAX_NAME_LEN) {
            return Err(OutboxError::OperatorName { name });
        }
        let text = format!("{name}\n");
        if fs::read_to_string(&path).ok().as_deref() != Some(text.as_str()) {
            write_atomic(&path, text.as_bytes())?;
        }
        Ok(Operator::Named(name))
    } else {
        match fs::remove_file(&path) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => Err(error).at("remove", &path)?,
        }
        Ok(Operator::Unnamed)
    }
}

/// The operator name in the `operator` file, when it holds a usable one.
///
/// The file is a convenience for Claude, never a security control, so a file
/// that someone edited into another shape reads as no name.
pub fn read_operator(config: &Config) -> Option<String> {
    let text = fs::read_to_string(config.operator_file()).ok()?;
    let name = text.strip_suffix('\n').unwrap_or(&text);
    is_slug(name, MAX_NAME_LEN).then(|| name.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::outbox::fixtures::config_for;
    use crate::testutil::{Route, Server, temp_dir};

    #[test]
    fn whoami_writes_the_operator_file_and_null_deletes_it() {
        let server = Server::start(vec![
            Route::token("sync", r#"{"access_token":"s"}"#),
            Route::get(
                "/whoami",
                r#"{"client_id":"c","operator":"operator-one","display_name":"O"}"#,
            )
            .then(
                200,
                r#"{"client_id":"c","operator":null,"display_name":null}"#,
            ),
        ]);
        let (dir, config) = config_for(&server, "outbox-whoami");

        assert_eq!(
            update_operator(&config).unwrap(),
            Operator::Named("operator-one".into())
        );
        assert_eq!(
            fs::read_to_string(config.operator_file()).unwrap(),
            "operator-one\n"
        );
        assert_eq!(read_operator(&config).as_deref(), Some("operator-one"));

        assert_eq!(update_operator(&config).unwrap(), Operator::Unnamed);
        assert!(!config.operator_file().exists());
        assert_eq!(read_operator(&config), None);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_whoami_that_fails_leaves_the_operator_file() {
        for route in [
            Route::get("/nothing", "x"),
            Route::get("/whoami", r#"{"operator":"Not A Slug"}"#),
            Route::get("/whoami", "not json"),
        ] {
            let server =
                Server::start(vec![Route::token("sync", r#"{"access_token":"s"}"#), route]);
            let (dir, config) = config_for(&server, "outbox-whoami-kept");
            fs::write(config.operator_file(), "operator-one\n").unwrap();

            assert!(update_operator(&config).is_err());
            assert_eq!(
                fs::read_to_string(config.operator_file()).unwrap(),
                "operator-one\n"
            );
            fs::remove_dir_all(&dir).unwrap();
        }
    }

    #[test]
    fn an_edited_operator_file_reads_as_no_name() {
        let dir = temp_dir("outbox-operator-edited");
        let config = Config::for_test(&dir, "http://127.0.0.1:9");
        fs::write(config.operator_file(), "operator-one\nX-Other: 1\n").unwrap();
        assert_eq!(read_operator(&config), None);
        fs::remove_dir_all(&dir).unwrap();
    }
}
