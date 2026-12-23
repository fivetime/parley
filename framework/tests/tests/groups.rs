//! Groups as a person uses them (GROUP-30 to GROUP-34, GROUP-50 to GROUP-53, GROUP-60 to
//! GROUP-63): the built `parley` in isolated Facade homes, meeting at a relay inside this test
//! process, so that nothing leaves the machine.

use std::io::{BufRead, BufReader};
use std::net::Ipv4Addr;
use std::process::{Child, ChildStdout, Stdio};
use std::sync::OnceLock;
use std::time::Instant;

use facade_scenarios::*;
use iroh_relay::server::{RelayConfig, Server, ServerConfig};

/// The address of a relay that runs until the test process ends.
fn relay() -> &'static str {
    static RELAY: OnceLock<String> = OnceLock::new();
    RELAY.get_or_init(|| {
        let (told, address) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let runtime = tokio::runtime::Runtime::new().expect("relay runtime");
            runtime.block_on(async {
                let mut config = ServerConfig::default();
                config.relay = Some(RelayConfig::new((Ipv4Addr::LOCALHOST, 0)));
                let server = Server::spawn(config).await.expect("start the relay");
                told.send(format!(
                    "http://{}",
                    server.http_addr().expect("relay address")
                ))
                .unwrap();
                std::future::pending::<()>().await;
            });
        });
        address
            .recv_timeout(secs(20))
            .expect("the relay did not start")
    })
}

/// A home whose groups meet at this test's relay.
fn home(test: &str) -> TestHome {
    let home = TestHome::new(test);
    std::fs::write(
        home.path.join("facade.json"),
        format!(r#"{{"group_relay": "{}"}}"#, relay()),
    )
    .unwrap();
    home
}

/// `parley invite` running in `home`, with what it has printed so far.
struct Inviting {
    child: Child,
    lines: BufReader<ChildStdout>,
    pub code: String,
    pub shown: String,
}

impl Inviting {
    fn start(home: &TestHome) -> Inviting {
        let mut child = home
            .command(&test_binaries().facade)
            .arg("invite")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("could not run facade");
        let mut lines = BufReader::new(child.stdout.take().unwrap());
        let mut shown = String::new();
        let mut code = None;
        while code.is_none() {
            let mut line = String::new();
            if lines.read_line(&mut line).unwrap() == 0 {
                let mut error = String::new();
                let _ = std::io::Read::read_to_string(child.stderr.as_mut().unwrap(), &mut error);
                panic!("invite ended before it showed a code: {shown}{error}");
            }
            code = line.trim().strip_prefix("parley join ").map(str::to_owned);
            shown.push_str(&line);
        }
        Inviting {
            child,
            lines,
            code: code.unwrap(),
            shown,
        }
    }

    /// The next line with text that `invite` prints; empty once it has ended.
    fn next_line(&mut self) -> String {
        loop {
            let mut line = String::new();
            if self.lines.read_line(&mut line).unwrap() == 0 || !line.trim().is_empty() {
                return line.trim_end().to_owned();
            }
        }
    }

    /// Stops the command as Ctrl-C does where the test can send it, and by ending it elsewhere.
    fn stop(mut self) {
        #[cfg(unix)]
        send_signal(self.child.id() as i32, 2);
        #[cfg(not(unix))]
        self.child.kill().unwrap();
        self.child.wait().unwrap();
    }
}

impl Drop for Inviting {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn refused(output: &std::process::Output) -> String {
    assert!(!output.status.success(), "{}", stdout(output));
    stderr(output).trim().to_owned()
}

/// GROUP-30, GROUP-31, GROUP-60, GROUP-61: the first invitation makes the group and shows a
/// code with the command to use it; the machine that joins sees both machines and who invited
/// it; the inviter is told who joined; both keep the group in a private file of their home.
#[test]
fn a_machine_joins_with_the_code_another_shows() {
    let (a, b) = (home("group-join-a"), home("group-join-b"));
    a.run_facade_ok(&[
        "machine",
        "rename",
        a.run_facade_ok(&["machine", "list"])
            .lines()
            .nth(1)
            .unwrap()
            .split_whitespace()
            .nth(1)
            .unwrap(),
        "office",
    ]);
    let mut inviting = Inviting::start(&a);
    assert!(
        inviting
            .shown
            .starts_with("Created a group with this machine.\n"),
        "{}",
        inviting.shown
    );
    assert!(
        inviting
            .shown
            .contains("valid for 10 minutes while this command runs"),
        "{}",
        inviting.shown
    );
    assert!(
        inviting.code.len() > 80
            && inviting
                .code
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
    );

    let joined = b.run_facade_ok(&["join", &inviting.code]);
    let table = Table::parse(
        joined
            .split("\n\n")
            .nth(1)
            .expect("a table after the first line"),
    );
    assert!(joined.starts_with("Joined the group.\n"), "{joined}");
    assert_eq!(table.column("Invited by"), ["-", "office"], "{joined}");
    assert_eq!(table.column("Name")[0], "office", "{joined}");
    assert!(
        table.column("Name")[1].ends_with("(this machine)"),
        "{joined}"
    );

    assert_eq!(
        inviting.next_line(),
        "Waiting for machines to join. Press Ctrl-C to stop."
    );
    assert!(inviting.next_line().ends_with(" joined."));
    for home in [&a, &b] {
        let file = home.path.join("framework").join("group.json");
        assert!(
            facade_base::files::is_private(&file).unwrap(),
            "{}",
            file.display()
        );
    }
    inviting.stop();
}

/// GROUP-32, GROUP-52, GROUP-62: a code lets nobody in once the command that showed it has
/// stopped; the machine that tried is in no group afterwards.
#[test]
fn a_code_ends_with_the_command_that_showed_it() {
    let (a, b) = (home("group-lapse-a"), home("group-lapse-b"));
    let inviting = Inviting::start(&a);
    let code = inviting.code.clone();
    inviting.stop();
    let stopped = Instant::now();
    // The invitation stands for 20 seconds after the command last asked.
    let mut error = String::new();
    let lapsed = wait_until(secs(40), || {
        let output = b.run_facade(&["join", &code]);
        error = stderr(&output);
        if output.status.success() {
            b.run_facade_ok(&["leave"]);
        }
        !output.status.success()
    });
    assert!(
        lapsed,
        "the code still let a machine in {:?} after its command stopped",
        stopped.elapsed()
    );
    assert_eq!(
        error.trim(),
        "Error: The join code is no longer valid. Ask for a new one with 'parley invite'."
    );
    assert!(!b.path.join("framework").join("group.json").exists());
    assert_eq!(
        refused(&b.run_facade(&["leave"])),
        "Error: This machine is in no group."
    );
}

/// GROUP-10, GROUP-53, GROUP-63: what is no join code is refused without touching the network,
/// a member cannot join a second group, and a code given in pieces is read as one.
#[test]
fn join_refuses_what_it_cannot_use() {
    let (a, b) = (home("group-refuse-a"), home("group-refuse-b"));
    assert_eq!(
        refused(&b.run_facade(&["join", "hello"])),
        "Error: This is not a complete join code."
    );
    let usage = refused(&b.run_facade(&["join"]));
    assert!(usage.contains("Usage: parley join <CODE>"), "{usage}");

    let inviting = Inviting::start(&a);
    let (head, tail) = inviting.code.split_at(30);
    b.run_facade_ok(&["join", &head.to_ascii_uppercase(), tail]);
    assert_eq!(
        refused(&b.run_facade(&["join", &inviting.code])),
        "Error: This machine is already in a group. Run 'parley leave' first to join another."
    );
    inviting.stop();
}

/// GROUP-38, GROUP-51, GROUP-64: a member that leaves tells the others and forgets the group;
/// the one that stayed no longer lists it, and the one that left can join again as a new
/// member.
#[test]
fn a_member_leaves_and_joins_again() {
    let (a, b) = (home("group-leave-a"), home("group-leave-b"));
    let mut inviting = Inviting::start(&a);
    b.run_facade_ok(&["join", &inviting.code]);
    assert_eq!(
        inviting.next_line(),
        "Waiting for machines to join. Press Ctrl-C to stop."
    );
    assert!(inviting.next_line().ends_with(" joined."));

    assert_eq!(
        b.run_facade_ok(&["leave"]).trim(),
        "Left the group. Every other machine knows."
    );
    assert!(!b.path.join("framework").join("group.json").exists());

    let again = b.run_facade_ok(&["join", &inviting.code]);
    assert_eq!(
        Table::parse(again.split("\n\n").nth(1).unwrap())
            .column("Name")
            .len(),
        2,
        "{again}"
    );
    assert!(inviting.next_line().ends_with(" joined."));
    inviting.stop();
    let alone = a.run_facade_ok(&["leave"]);
    assert!(alone.starts_with("Left the group."), "{alone}");
}
