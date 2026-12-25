// SPDX-License-Identifier: GPL-3.0-or-later

//! The output of the failures that a person, a script or a hook can meet.
//!
//! Each case runs the real program, and `tests/command_line.txt` records what
//! it prints, its exit code, and the words that it leaves in the run log. A
//! change of one byte there is a change that a user can see, so the record
//! changes only together with a decision to change the output.
//!
//! Three values differ between two machines: the folder of the test, the
//! address of the test server, and the text of an error of the operating
//! system. The record holds a name in angle brackets for each.
//!
//! A failure that needs a document with a trusted signature, such as a release
//! that is older than the installed one, is recorded in `src/main.rs`: the
//! trusted keys are compiled in, and only a unit test can replace them.

use std::fs;
use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// The recorded output: one `== name` line for each case, and its output.
const RECORD: &str = include_str!("command_line.txt");

/// A port that refuses a connection. It lies below the range of free ports.
const CLOSED: &str = "http://127.0.0.1:1";

/// A signature of the right shape that no key made.
const NO_SIGNATURE: &str = "00000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000";

/// Every setting of a client with a credential, without the two URLs.
const CREDENTIAL: [(&str, &str); 2] = [
    ("SWETSI_CLIENT_ID", "the-client-id"),
    ("SWETSI_CLIENT_SECRET", "the-client-secret"),
];

/// One reply of the test server: the status and the body.
type Reply = (u16, String);

/// Starts a server that answers each request with `route`, which reads the
/// method with the path, and the body. Returns the base URL.
///
/// The thread ends with the test program. It holds a port and no file.
fn serve(route: impl Fn(&str, &str) -> Reply + Send + 'static) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a loopback port is free");
    let base = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            answer(stream, &route);
        }
    });
    base
}

/// Reads one request, and writes the reply of `route`.
fn answer(mut stream: TcpStream, route: &impl Fn(&str, &str) -> Reply) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let mut bytes = Vec::new();
    let mut chunk = [0u8; 4096];
    let (head, body) = loop {
        let text = String::from_utf8_lossy(&bytes).into_owned();
        if let Some((head, body)) = text.split_once("\r\n\r\n") {
            let length = head
                .lines()
                .filter_map(|line| line.split_once(':'))
                .find(|(name, _)| name.eq_ignore_ascii_case("content-length"))
                .and_then(|(_, value)| value.trim().parse::<usize>().ok())
                .unwrap_or(0);
            if body.len() >= length {
                break (head.to_string(), body.to_string());
            }
        }
        match stream.read(&mut chunk) {
            Ok(0) | Err(_) => return,
            Ok(read) => bytes.extend_from_slice(&chunk[..read]),
        }
    };
    let mut words = head.split_whitespace();
    let method = words.next().unwrap_or_default();
    let target = words.next().unwrap_or_default();
    let path = target.split('?').next().unwrap_or_default();
    let (status, reply) = route(&format!("{method} {path}"), &body);
    let _ = write!(
        stream,
        "HTTP/1.1 {status} Status\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}",
        reply.len()
    );
    let _ = stream.shutdown(Shutdown::Write);
    let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
    while matches!(stream.read(&mut chunk), Ok(read) if read > 0) {}
}

/// The reply for a route that the server does not have.
fn no_route() -> Reply {
    (404, r#"{"error":"no such route"}"#.to_string())
}

/// A server that answers `path` alone, with `status` and `body`.
fn one_route(path: &'static str, status: u16, body: &str) -> String {
    let body = body.to_string();
    serve(move |target, _| {
        if target == path {
            (status, body.clone())
        } else {
            no_route()
        }
    })
}

/// A signed envelope that no trusted key signed.
fn unsigned(payload: &str) -> String {
    format!(r#"{{"payload":{payload:?},"signature":"{NO_SIGNATURE}"}}"#)
}

/// A server that gives a token for every scope, and answers the other routes
/// with `route`.
fn with_tokens(route: impl Fn(&str, &str) -> Reply + Send + 'static) -> String {
    serve(move |target, body| {
        if target == "POST /oauth2/token" {
            (200, r#"{"access_token":"t"}"#.to_string())
        } else {
            route(target, body)
        }
    })
}

/// The folders of one case, which nothing else uses.
struct Machine {
    dir: PathBuf,
}

impl Machine {
    fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "brainmaker-cli-{}-{nanos}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(dir.join("home")).unwrap();
        fs::create_dir_all(dir.join("root")).unwrap();
        Self { dir }
    }

    fn root(&self) -> PathBuf {
        self.dir.join("root")
    }

    /// Writes a file below the folder of the case, with its directories.
    fn write(&self, path: &str, bytes: impl AsRef<[u8]>) -> PathBuf {
        let path = path.split('/').fold(self.dir.clone(), |p, s| p.join(s));
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, bytes).unwrap();
        path
    }

    /// Puts an installed release in place, with the sequence 7.
    fn install(&self) {
        self.write("root/content/CLAUDE.md", "# Briefing\n");
        self.write(
            "root/state.json",
            r#"{"hash":"a1b2c3d4","updated_at_unix":1790000000,"sequence":7}"#,
        );
    }

    /// Puts a note in the outbox that is old enough to send.
    fn note(&self, name: &str) {
        let path = self.write(
            &format!("root/outbox/{name}"),
            "---\nkind: fact\ndomain: damac\n---\n\n# Lezione\n",
        );
        let file = fs::File::options().write(true).open(path).unwrap();
        file.set_modified(SystemTime::now() - Duration::from_mins(2))
            .unwrap();
    }

    /// Runs the program and returns its transcript: the exit code, standard
    /// output, standard error, and the words of the run log.
    fn run(&self, server: &str, env: &[(&str, &str)], args: &[&str]) -> String {
        use std::fmt::Write as _;

        let mut command = Command::new(env!("CARGO_BIN_EXE_brainmaker"));
        for (key, _) in std::env::vars_os() {
            let name = key.to_string_lossy();
            if name.starts_with("BRAINMAKER_") || name.starts_with("SWETSI_") {
                command.env_remove(&key);
            }
        }
        let home = self.dir.join("home");
        let output = command
            .args(args)
            .arg("--dir")
            .arg(self.root())
            .current_dir(&home)
            .env("HOME", &home)
            .env("USERPROFILE", &home)
            .envs(env.iter().copied())
            .stdin(Stdio::null())
            .output()
            .expect("the program runs");

        let mut transcript = format!("exit {}\n", output.status.code().unwrap_or(-1));
        let stdout = String::from_utf8(output.stdout).unwrap();
        // `status` also prints facts of the machine that runs the test.
        let is_status = args.first() == Some(&"status") && output.status.success();
        for line in stdout.lines() {
            let kept = ["latest ", "state ", "published ", "update "];
            if !is_status || kept.iter().any(|start| line.starts_with(start)) {
                let _ = writeln!(transcript, "out {line}");
            }
        }
        for line in String::from_utf8(output.stderr).unwrap().lines() {
            let _ = writeln!(transcript, "err {line}");
        }
        for line in fs::read_to_string(self.root().join("diagnostics.jsonl"))
            .unwrap_or_default()
            .lines()
        {
            let _ = writeln!(transcript, "log {}", logged(line));
        }
        self.neutral(&transcript, server)
    }

    /// Puts a name in place of each value that differs between two machines.
    fn neutral(&self, text: &str, server: &str) -> String {
        let mut text = text.replace(&self.dir.display().to_string(), "<dir>");
        if cfg!(windows) {
            // A quoted path holds each backslash twice.
            let quoted = format!("{:?}", self.dir.display().to_string());
            text = text
                .replace(quoted.trim_matches('"'), "<dir>")
                .replace("\\\\", "/")
                .replace('\\', "/");
        }
        if !server.is_empty() {
            text = text.replace(server, "<server>");
        }
        let refused = TcpStream::connect("127.0.0.1:1").unwrap_err().to_string();
        let missing = fs::read(self.dir.join("missing")).unwrap_err().to_string();
        text.replace(&refused, "<refused>")
            .replace(&missing, "<not found>")
    }
}

impl Drop for Machine {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

/// The words of one line of the run log, without its ID and its time.
fn logged(line: &str) -> String {
    let line: serde_json::Value = serde_json::from_str(line).expect("a line of JSON");
    line.as_object()
        .unwrap()
        .iter()
        .filter(|(key, _)| !matches!(key.as_str(), "id" | "at_unix"))
        .map(|(key, value)| format!("{key}={value}"))
        .collect::<Vec<_>>()
        .join(" ")
}

/// The recorded transcript of the case `name`.
fn recorded(name: &str) -> String {
    let record = RECORD.replace("\r\n", "\n");
    record
        .split("== ")
        .find_map(|case| case.strip_prefix(&format!("{name}\n")))
        .unwrap_or_default()
        .trim_end()
        .to_string()
}

/// Compares the transcripts of some cases with the record, and names every
/// case that differs.
fn check(cases: &[(&str, String)]) {
    let changed: Vec<String> = cases
        .iter()
        .filter(|(name, transcript)| transcript.trim_end() != recorded(name))
        .map(|(name, transcript)| format!("== {name}\n{transcript}"))
        .collect();
    assert!(
        changed.is_empty(),
        "the output differs from tests/command_line.txt. The program now prints:\n\n{}",
        changed.join("\n")
    );
}

#[test]
fn a_wrong_argument_prints_what_it_printed_before() {
    let run = |args: &[&str]| Machine::new().run("", &[], args);
    check(&[
        ("unknown argument", run(&["frobnicate"])),
        ("second command", run(&["sync", "status"])),
        ("option without a value", run(&["--url"])),
        ("option in place of a path", run(&["--config", "-q"])),
        ("option in place of a url", run(&["--url", "-q"])),
        ("option twice", run(&["--url", "a", "--url", "b"])),
        (
            "limit out of range",
            run(&["admin", "syncs", "x", "--limit", "0"]),
        ),
        ("option without effect", run(&["status", "--force"])),
        ("endpoints without json", run(&["status", "--endpoints"])),
        ("settings with uninstall", run(&["uninstall", "--url", "a"])),
        ("admin alone", run(&["admin"])),
        ("admin with a wrong word", run(&["admin", "frobnicate"])),
        ("pull-outbox alone", run(&["admin", "pull-outbox"])),
        ("syncs alone", run(&["admin", "syncs"])),
        ("diagnose alone", run(&["admin", "diagnose"])),
        ("retire alone", run(&["admin", "retire"])),
    ]);
}

#[test]
fn a_configuration_that_does_not_load_prints_what_it_printed_before() {
    let run = |env: &[(&str, &str)], args: &[&str]| Machine::new().run("", env, args);
    let import = |bytes: &[u8]| {
        let machine = Machine::new();
        let file = machine.write("given.env", bytes);
        let file = file.display().to_string();
        let transcript = machine.run("", &[], &["status", "--quiet", "--config", &file]);
        assert!(Path::new(&file).is_file(), "a refused file stays");
        transcript
    };
    let stored = |bytes: &[u8]| {
        let machine = Machine::new();
        machine.write("root/confidential/config.enc", bytes);
        machine.run("", &[], &["status"])
    };
    let missing = {
        let machine = Machine::new();
        let file = machine.dir.join("missing.env").display().to_string();
        let given = machine.run("", &[], &["status", "--config", &file]);
        let named = machine.run("", &[("BRAINMAKER_CONFIG", &file)], &["status"]);
        (given, named)
    };
    let base = ("BRAINMAKER_API_BASE", CLOSED);
    let issuer = ("SWETSI_JWT_ENDPOINT", CLOSED);
    let [id, secret] = CREDENTIAL;
    check(&[
        ("no configuration", run(&[], &["sync"])),
        (
            "url without a scheme",
            run(&[], &["status", "--url", "nonsense"]),
        ),
        (
            "url without tls",
            run(&[], &["status", "--url", "http://api.example.test"]),
        ),
        ("renamed key", run(&[("SWETSI_API_BASE", "x")], &["status"])),
        ("half a credential", run(&[base, id], &["status"])),
        (
            "old token",
            run(&[base, ("SWETSI_TOKEN", "x")], &["status"]),
        ),
        (
            "client id with a colon",
            run(
                &[base, issuer, ("SWETSI_CLIENT_ID", "a:b"), secret],
                &["status"],
            ),
        ),
        (
            "client secret that no header can carry",
            run(
                &[base, issuer, id, ("SWETSI_CLIENT_SECRET", "a\u{e8}b")],
                &["status"],
            ),
        ),
        (
            "route that is a url",
            run(
                &[base, ("BRAINMAKER_WHOAMI_PATH", "http://x/")],
                &["status"],
            ),
        ),
        (
            "route that leaves the base",
            run(&[base, ("BRAINMAKER_WHOAMI_PATH", "a/../b")], &["status"]),
        ),
        (
            "route with a space",
            run(&[base, ("BRAINMAKER_WHOAMI_PATH", "a b")], &["status"]),
        ),
        (
            "empty route",
            run(&[base, ("BRAINMAKER_WHOAMI_PATH", "/")], &["status"]),
        ),
        ("missing file", missing.0),
        ("missing file in the environment", missing.1),
        (
            "empty config variable",
            run(&[("BRAINMAKER_CONFIG", "")], &["status"]),
        ),
        ("file with a bad line", import(b"# x\nnonsense\n")),
        ("file with an empty key", import(b"=x\n")),
        ("file with a bad key", import(b"a b=x\n")),
        ("file without a line", import(b"# nothing\n")),
        ("file without the base", import(b"SWETSI_CLIENT_ID=x\n")),
        ("file that is not text", import(b"\xff\xfe\n")),
        (
            "file that is too large",
            import("x".repeat(64 * 1024 + 1).as_bytes()),
        ),
        (
            "file with a bad route",
            import(b"BRAINMAKER_API_BASE=https://api.example.test\nBRAINMAKER_OUTBOX_PATH=..\n"),
        ),
        ("truncated store", stored(b"BMKR1")),
        ("store with another header", stored(&[b'x'; 64])),
        (
            "corrupt store",
            stored(&[b"BMKR1".as_slice(), &[7u8; 64]].concat()),
        ),
    ]);
}

#[test]
fn a_file_with_an_unknown_key_prints_a_warning_and_no_part_of_the_line() {
    // The second half of a secret that wrapped. Its padding makes it a key.
    const WRAPPED: &str = "kX7vQp2mZr9w=";

    // Runs one command that imports a file with `last` as its last line.
    let import = |last: &str, server: &str, args: &[&str]| {
        let machine = Machine::new();
        machine.install();
        let file = machine.write(
            "given.env",
            format!(
                "# issued\nBRAINMAKER_API_BASE={CLOSED}\nSWETSI_JWT_ENDPOINT={CLOSED}\n\
                 SWETSI_CLIENT_ID=the-client-id\nSWETSI_CLIENT_SECRET=first-half\n{last}\n"
            ),
        );
        let path = file.display().to_string();
        let transcript = run_at(&machine, server, &[args, &["--config", &path]].concat());
        assert!(!file.exists(), "the import leaves the file");
        // A system without a machine identifier prints one more warning.
        let transcript: String = transcript
            .lines()
            .filter(|line| !line.contains("this system gives no machine identifier"))
            .flat_map(|line| [line, "\n"])
            .collect();
        for part in WRAPPED.as_bytes().windows(4) {
            let part = std::str::from_utf8(part).unwrap();
            assert!(!transcript.contains(part), "{part:?} is in {transcript}");
        }
        (machine, transcript)
    };
    let fleet = with_tokens(|target, _| match target {
        "GET /admin/clients" => (
            200,
            r#"{"generated_at":"2026-10-01T10:00:00+02:00","bundle":{},"clients":[]}"#.to_string(),
        ),
        _ => no_route(),
    });

    let (machine, push) = import(WRAPPED, CLOSED, &["push"]);
    let again = machine.run("", &[], &["push"]);
    // The hook reads this output, which is the same without the unknown key.
    let context = machine.run("", &[], &["session-context"]);
    let (machine, _) = import("", CLOSED, &["push"]);
    assert_eq!(context, machine.run("", &[], &["session-context"]));

    check(&[
        ("file with an unknown key", push),
        ("next run after an unknown key", again),
        (
            "file with an unknown key and --quiet",
            import(WRAPPED, CLOSED, &["push", "--quiet"]).1,
        ),
        (
            "file with an unknown key and --json",
            import(WRAPPED, &fleet, &["admin", "status", "--json"]).1,
        ),
    ]);
}

#[test]
fn a_failed_content_check_prints_what_it_printed_before() {
    // One answer to the content check: with nothing installed, and as a
    // notice beside installed content.
    let both = |server: &str| {
        let empty = Machine::new().run(server, &[], &["sync", "--url", server]);
        let machine = Machine::new();
        machine.install();
        let args = ["sync", "--no-update-check", "--url", server];
        format!("{empty}{}", machine.run(server, &[], &args))
    };
    let latest = |status, body: &str| both(&one_route("GET /content/latest", status, body));
    let order = format!(r#"{{"error":"retired","removal":{}}}"#, unsigned("{}"));
    check(&[
        ("unreachable server", both(CLOSED)),
        ("answer 401", latest(401, r#"{"error":"no token"}"#)),
        (
            "answer 403 as a page",
            latest(403, "<html>\n<b>Denied</b>\n</html>"),
        ),
        (
            "answer 404",
            latest(404, r#"{"error":"no content release is published"}"#),
        ),
        (
            "answer 410 without an order",
            latest(410, r#"{"error":"this client is retired"}"#),
        ),
        ("answer 410 without a body", latest(410, "")),
        (
            "answer 410 with an order that no key signed",
            latest(410, &order),
        ),
        (
            "answer 410 with a malformed signature",
            latest(410, r#"{"removal":{"payload":"{}","signature":"zz"}}"#),
        ),
        ("answer 500", latest(500, "")),
        ("answer that is not json", latest(200, "nonsense")),
        (
            "release without a signature",
            latest(200, r#"{"hash":"a1b2c3d4"}"#),
        ),
        ("release that no key signed", latest(200, &unsigned("{}"))),
        (
            "release with a short signature",
            latest(200, r#"{"payload":"{}","signature":"00"}"#),
        ),
        (
            "release with a signature of other letters",
            latest(200, &unsigned("{}").replace("00000000", "zzzzzzzz")),
        ),
        (
            "release check that is too long",
            latest(200, &"x".repeat(1024 * 1024 + 1)),
        ),
    ]);
}

#[test]
fn a_refused_token_prints_what_it_printed_before() {
    let ask = |issuer: &str| {
        let env = [
            CREDENTIAL[0],
            CREDENTIAL[1],
            ("SWETSI_JWT_ENDPOINT", issuer),
        ];
        Machine::new().run(issuer, &env, &["sync", "--url", CLOSED])
    };
    let token = |status, body: &str| ask(&one_route("POST /oauth2/token", status, body));
    check(&[
        ("unreachable issuer", ask(CLOSED)),
        (
            "refused credentials",
            token(
                401,
                r#"{"error":"invalid_client","error_description":"unknown client"}"#,
            ),
        ),
        ("refused scope", token(400, r#"{"error":"invalid_scope"}"#)),
        ("issuer without the route", token(404, "")),
        ("issuer that fails", token(503, "down")),
        ("token answer that is not json", token(200, "nonsense")),
        ("token answer without a token", token(200, "{}")),
        ("empty token", token(200, r#"{"access_token":""}"#)),
        (
            "token with a line feed",
            token(200, r#"{"access_token":"a\nb"}"#),
        ),
        (
            "token that is too long",
            token(
                200,
                &format!(r#"{{"access_token":"{}"}}"#, "a".repeat(8193)),
            ),
        ),
        (
            "token of another type",
            token(200, r#"{"access_token":"a","token_type":"mac"}"#),
        ),
    ]);
}

#[test]
fn a_failed_software_check_prints_what_it_printed_before() {
    let update = |server: &str| Machine::new().run(server, &[], &["self-update", "--url", server]);
    let manifest =
        |status, body: &str| update(&one_route("GET /software/brainmaker", status, body));
    let status = |server: &str| Machine::new().run(server, &[], &["status", "--url", server]);
    check(&[
        ("update from an unreachable server", update(CLOSED)),
        ("update that is not there", manifest(404, "")),
        ("manifest that is not json", manifest(200, "[]")),
        (
            "manifest that no key signed",
            manifest(200, &unsigned("{}")),
        ),
        (
            "manifest with a malformed signature",
            manifest(200, r#"{"payload":"{}","signature":"zz"}"#),
        ),
        ("status of an unreachable server", status(CLOSED)),
        (
            "status of a server that no key signs for",
            status(&serve(|target, _| match target {
                "GET /content/latest" | "GET /software/brainmaker" => (200, unsigned("{}")),
                _ => no_route(),
            })),
        ),
    ]);
}

#[test]
fn a_failed_push_prints_what_it_printed_before() {
    let push = |server: &str, issuer: &str| {
        let machine = Machine::new();
        machine.note("2026-09-30-a.md");
        let env = [
            CREDENTIAL[0],
            CREDENTIAL[1],
            ("SWETSI_JWT_ENDPOINT", issuer),
        ];
        let env = if issuer.is_empty() { &[][..] } else { &env[..] };
        machine.run(server, env, &["push", "--url", server])
    };
    let answered = |status, body: &'static str| {
        let server = with_tokens(move |_, _| (status, body.to_string()));
        push(&server, &server)
    };
    let no_scope = one_route("POST /oauth2/token", 400, r#"{"error":"invalid_scope"}"#);
    check(&[
        ("note to an unreachable server", push(CLOSED, "")),
        ("note without the scope", push(&no_scope, &no_scope)),
        ("note refused", answered(401, r#"{"error":"no"}"#)),
        ("note to a server that fails", answered(500, "")),
        (
            "note that breaks a rule of the server",
            answered(422, r#"{"error":"bad note"}"#),
        ),
        ("note while another run sends", {
            let machine = Machine::new();
            machine.note("2026-09-30-a.md");
            let lock = machine.write("root/.outbox.lock", "");
            let held = fs::File::options().write(true).open(lock).unwrap();
            held.try_lock().unwrap();
            machine.run("", &[], &["push", "--url", CLOSED])
        }),
    ]);
}

#[test]
fn a_failed_sync_step_after_the_content_prints_what_it_printed_before() {
    let sync = |whoami: Reply| {
        let server = with_tokens(move |target, _| match target {
            "GET /whoami" => whoami.clone(),
            "POST /outbox/2026-09-30-a.md" => (503, String::new()),
            _ => no_route(),
        });
        let machine = Machine::new();
        machine.install();
        machine.note("2026-09-30-a.md");
        let env = [
            CREDENTIAL[0],
            CREDENTIAL[1],
            ("SWETSI_JWT_ENDPOINT", server.as_str()),
        ];
        machine.run(&server, &env, &["sync", "--url", &server])
    };
    check(&[
        ("operator that is not there", sync((404, String::new()))),
        (
            "operator that is not json",
            sync((200, "nonsense".to_string())),
        ),
        (
            "operator with a bad name",
            sync((200, r#"{"operator":"A B"}"#.to_string())),
        ),
    ]);
}

#[test]
fn a_failed_link_prints_what_it_printed_before() {
    let link = |before: &dyn Fn(&Machine), command: &str| {
        let machine = Machine::new();
        before(&machine);
        let claude = machine.dir.join("claude").display().to_string();
        machine.run(
            "",
            &[],
            &[command, "--url", CLOSED, "--claude-dir", &claude],
        )
    };
    let role = {
        let server = one_route("POST /oauth2/token", 500, "");
        let machine = Machine::new();
        machine.install();
        let env = [
            CREDENTIAL[0],
            CREDENTIAL[1],
            ("SWETSI_JWT_ENDPOINT", server.as_str()),
        ];
        machine.run(&server, &env, &["link", "--url", CLOSED])
    };
    let settings = |text: &'static str| {
        link(
            &move |machine: &Machine| {
                machine.install();
                machine.write("claude/settings.json", text);
            },
            "link",
        )
    };
    check(&[
        ("link without content", link(&|_| {}, "link")),
        ("link with an unknown role", role),
        ("settings that are not json", settings("nonsense")),
        (
            "settings with hooks of another shape",
            settings(r#"{"hooks":[]}"#),
        ),
        (
            "settings with a list of another shape",
            settings(r#"{"hooks":{"SessionStart":{}}}"#),
        ),
        (
            "damaged block",
            link(
                &|machine| {
                    machine.write("claude/CLAUDE.md", "<!-- brainmaker-link: start -->\n");
                },
                "unlink",
            ),
        ),
        (
            "briefing that is not text",
            link(
                &|machine| {
                    machine.write("claude/CLAUDE.md", b"\xff\xfe");
                },
                "unlink",
            ),
        ),
        (
            "uninstall without an answer",
            Machine::new().run("", &[], &["uninstall"]),
        ),
    ]);
}

/// Runs an admin command against `server`, which is also the issuer.
fn run_at(machine: &Machine, server: &str, args: &[&str]) -> String {
    let env = [
        CREDENTIAL[0],
        CREDENTIAL[1],
        ("SWETSI_JWT_ENDPOINT", server),
    ];
    let args = [args, &["--url", server]].concat();
    machine.run(server, &env, &args)
}

#[test]
fn a_failed_admin_command_prints_what_it_printed_before() {
    let admin = |status, body: &'static str, args: &[&str]| {
        let server = with_tokens(move |_, _| (status, body.to_string()));
        run_at(&Machine::new(), &server, args)
    };
    let pull = |body: &'static str| {
        let machine = Machine::new();
        let into = machine.dir.join("home").display().to_string();
        let server = with_tokens(move |_, _| (200, body.to_string()));
        run_at(&machine, &server, &["admin", "pull-outbox", &into])
    };
    let busy = {
        let machine = Machine::new();
        let into = machine.dir.join("home").display().to_string();
        let lock = machine.write("root/.admin.lock", "");
        let held = fs::File::options().write(true).open(lock).unwrap();
        held.try_lock().unwrap();
        run_at(&machine, CLOSED, &["admin", "pull-outbox", &into])
    };
    let nowhere = {
        let machine = Machine::new();
        let into = machine.dir.join("missing").display().to_string();
        run_at(&machine, CLOSED, &["admin", "pull-outbox", &into])
    };
    let no_scope = one_route("POST /oauth2/token", 400, r#"{"error":"invalid_scope"}"#);
    check(&[
        (
            "admin with an unreachable issuer",
            run_at(&Machine::new(), CLOSED, &["admin", "status"]),
        ),
        (
            "admin without the scope",
            run_at(&Machine::new(), &no_scope, &["admin", "status"]),
        ),
        (
            "fleet refused",
            admin(403, r#"{"error":"not an admin"}"#, &["admin", "status"]),
        ),
        (
            "fleet that is not json",
            admin(200, "nonsense", &["admin", "status"]),
        ),
        ("busy lock", busy),
        ("notes into a missing folder", nowhere),
        ("notes of another shape", pull(r#"{"notes":1}"#)),
    ]);
}

#[test]
fn an_admin_command_for_one_client_prints_what_it_printed_before() {
    const FLEET: &str = r#"{"generated_at":"2026-10-01T10:00:00+02:00","bundle":{},"clients":[{"client_id":"abc","operator":"operator-one","retired":false,"notes_pushed_total":0,"notes_pushed_7d":0}]}"#;

    // The fleet view answers, and the route of the one client does not.
    let client = |args: &[&str], key: Option<&str>| {
        let server = with_tokens(|target, _| match target {
            "GET /admin/clients" => (200, FLEET.to_string()),
            _ => no_route(),
        });
        let machine = Machine::new();
        if let Some(key) = key {
            machine.write("root/removal-signing.key", key);
        }
        run_at(&machine, &server, args)
    };
    check(&[
        (
            "syncs of an unknown operator",
            client(&["admin", "syncs", "nobody"], None),
        ),
        (
            "syncs of a bad client id",
            client(&["admin", "syncs", "--client", "A B"], None),
        ),
        (
            "syncs of a bad operator",
            client(&["admin", "syncs", "A B"], None),
        ),
        (
            "syncs that are not there",
            client(&["admin", "syncs", "operator-one"], None),
        ),
        (
            "diagnose of an unknown client",
            client(&["admin", "diagnose", "--client", "xyz"], None),
        ),
        (
            "diagnose of an unknown operator",
            client(&["admin", "diagnose", "nobody"], None),
        ),
        (
            "diagnose that is not there",
            client(&["admin", "diagnose", "operator-one"], None),
        ),
        (
            "retire without a key",
            client(&["admin", "retire", "operator-one", "--yes"], None),
        ),
        (
            "retire with a key of other letters",
            client(&["admin", "retire", "operator-one", "--yes"], Some("zz")),
        ),
        (
            "retire with a key of odd length",
            client(&["admin", "retire", "operator-one", "--yes"], Some("abc")),
        ),
        (
            "retire with a key of another kind",
            client(&["admin", "retire", "operator-one", "--yes"], Some("abcd")),
        ),
    ]);
}
