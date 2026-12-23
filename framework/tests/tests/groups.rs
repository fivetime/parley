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
use serde_json::json;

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

    /// Stops the command as Ctrl-C does where the test can send it, and by ending it where it
    /// cannot: on Windows, and where whatever started the tests has them ignore the signal.
    fn stop(mut self) {
        #[cfg(unix)]
        {
            send_signal(self.child.id() as i32, 2);
            if wait_until(secs(2), || self.child.try_wait().unwrap().is_some()) {
                return;
            }
        }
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

/// Gives the machine of `home` a name, since every home of a test is on one computer.
fn name(home: &TestHome, name: &str) {
    let machines = home.run_facade_ok(&["machine", "list"]);
    let id = machines
        .lines()
        .nth(1)
        .and_then(|row| row.split_whitespace().nth(1))
        .expect("this machine's row");
    home.run_facade_ok(&["machine", "rename", id, name]);
}

/// Two machines in one group, `office` and `laptop`, each with an agent that keeps its daemon.
fn grouped(test: &str) -> (TestHome, TestAgent, TestHome, TestAgent) {
    let (a, b) = (home(&format!("{test}-a")), home(&format!("{test}-b")));
    name(&a, "office");
    name(&b, "laptop");
    let (alice, bob) = (a.start_fake("alice"), b.start_fake("bob"));
    let inviting = Inviting::start(&a);
    b.run_facade_ok(&["join", &inviting.code]);
    inviting.stop();
    (a, alice, b, bob)
}

/// What the daemon of `home` wrote about its group and its machine sessions.
fn logs(home: &TestHome) -> String {
    std::fs::read_to_string(home.path.join("framework/logs/daemon.log"))
        .unwrap_or_default()
        .lines()
        .filter(|line| line.contains("group") || line.contains("machine"))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Waits until `parley list` in `home` shows an agent of that name.
fn lists(home: &TestHome, agent: &str) -> bool {
    wait_until(secs(20), || home.list_table().row("Name", agent).is_some())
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
    name(&a, "office");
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

/// GROUP-70, GROUP-74, GROUP-77: the machines of a group list each other's agents and send
/// them messages, a person's and an agent's alike. A member is shown who an agent is, not the
/// folder it works in. Starting, stopping, typing and reading the screen on another member's
/// machine are refused there.
#[test]
fn members_list_each_others_agents_and_send_them_messages() {
    let (a, alice, b, bob) = grouped("group-talk");
    assert!(lists(&b, "alice"), "{}", b.run_facade_ok(&["list"]));
    assert!(lists(&a, "bob"), "{}", a.run_facade_ok(&["list"]));
    let (alice_at, bob_at) = (format!("{}@office", alice.id), format!("{}@laptop", bob.id));

    let shown = b.listed_agent("alice").expect("alice in laptop's list");
    assert_eq!(shown["address"], alice_at.as_str(), "{shown}");
    assert_eq!(shown["folder"], "", "{shown}");
    let own = b.listed_agent("bob").unwrap();
    assert_ne!(own["folder"], "", "{own}");

    b.run_facade_ok(&["send", &alice_at, "hello from the laptop"]);
    assert!(
        wait_for_screen_text(&a, &alice_at, "hello from the laptop"),
        "{}",
        a.screen(&alice_at)
    );
    a.run_facade_ok(&["send", &bob_at, "hello from the office"]);
    assert!(
        wait_for_screen_text(&b, &bob_at, "hello from the office"),
        "{}",
        b.screen(&bob_at)
    );

    // An agent sees and writes to the other machine's agent as a person does, and gets its
    // reply.
    let mut alice_tools = McpTestClient::open_configured(&a, &alice.id);
    let mut bob_tools = McpTestClient::open_configured(&b, &bob.id);
    let seen = alice_tools.call("list_agents", json!({}));
    assert!(seen.to_string().contains(&bob_at), "{seen}");
    let sent = alice_tools.call(
        "send_message",
        json!({ "to": bob_at, "text": "a question from alice" }),
    );
    assert_eq!(sent["status"], "success", "{sent}");
    assert!(
        wait_for_screen_text(&b, &bob_at, "a question from alice"),
        "{}",
        b.screen(&bob_at)
    );
    let inbox = bob_tools.call("read_messages", json!({ "last": 1 }));
    let received = &inbox["data"]["messages"][0];
    assert_eq!(received["from"], alice_at.as_str(), "{inbox}");
    let reply = bob_tools.call(
        "send_message",
        json!({ "to": received["from"], "text": "an answer from bob", "reply_to": received["id"] }),
    );
    assert_eq!(reply["status"], "success", "{reply}");
    assert!(
        wait_for_screen_text(&a, &alice_at, "an answer from bob"),
        "{}",
        a.screen(&alice_at)
    );
    for tool in ["stop_agent", "read_screen"] {
        let refused = bob_tools.call(tool, json!({ "agent": alice_at }));
        assert_eq!(refused["status"], "failure", "{tool}: {refused}");
    }

    for refused_command in [
        vec!["stop", &alice_at],
        vec!["screen", &alice_at],
        vec!["type", &alice_at, "ls"],
        vec!["rename", &alice_at, "mallory"],
        vec!["start", "-d", "--machine", "office", "fake"],
    ] {
        let said = refused(&b.run_facade(&refused_command));
        assert!(
            said.contains("can do nothing else here"),
            "{refused_command:?}: {said}"
        );
    }
    assert!(a.list_state("alice").is_some(), "alice still runs");
    assert!(!a.screen(&alice_at).contains("ls\n"));
}

/// GROUP-78, GROUP-79: a member whose daemon starts again is with its group again by the
/// time its first command answers, whichever of the two is the one that opens the session,
/// and the member that stayed sees what the other starts afterwards.
#[test]
fn a_member_that_starts_again_is_with_its_group_again() {
    let (a, _alice, b, _bob) = grouped("group-again");
    assert!(lists(&b, "alice") && lists(&a, "bob"));

    b.kill_home_processes();
    let listed = b.run_facade_ok(&["list"]);
    assert!(
        listed.contains("alice"),
        "{listed}\n{}\n{}",
        logs(&b),
        logs(&a)
    );
    b.start_fake("carol");
    assert!(lists(&a, "carol"), "{}", a.run_facade_ok(&["list"]));

    a.kill_home_processes();
    let listed = a.run_facade_ok(&["list"]);
    assert!(
        listed.contains("carol"),
        "{listed}\n{}\n{}",
        logs(&a),
        logs(&b)
    );
    a.start_fake("dave");
    assert!(lists(&b, "dave"), "{}", b.run_facade_ok(&["list"]));
}

/// GROUP-38: a machine that left is gone from the other's list, and its agents with it.
#[test]
fn a_machine_that_left_is_gone_from_the_lists() {
    let (a, _alice, b, _bob) = grouped("group-gone");
    assert!(lists(&b, "alice") && lists(&a, "bob"));
    // GROUP-65: the machine list names the group's members and says which of them run.
    let machines = a.run_facade_ok(&["machine", "list"]);
    let group = machines
        .split("\n\nGroup (experimental)\n")
        .nth(1)
        .unwrap_or_else(|| panic!("no group in {machines}"));
    let table = Table::parse(group);
    assert_eq!(table.column("Name"), ["office", "laptop"], "{machines}");
    assert_eq!(
        table.column("State"),
        ["This machine", "Online"],
        "{machines}"
    );
    b.kill_home_processes();
    assert!(
        wait_until(secs(60), || a
            .run_facade_ok(&["machine", "list"])
            .contains("Not running")),
        "{}",
        a.run_facade_ok(&["machine", "list"])
    );
    assert!(lists(&b, "alice"), "laptop is back");

    b.run_facade_ok(&["leave"]);
    assert!(
        wait_until(secs(20), || a.list_table().row("Name", "bob").is_none()),
        "{}",
        a.run_facade_ok(&["list"])
    );
    assert!(b.list_table().row("Name", "alice").is_none());
}
