//! Who may type into an agent's terminal (SEC-48, SEC-49): people always; other agents only where the
//! person who started or resumed the agent gave `--allow-takeover`.

use facade_scenarios::serde_json::{Value, json};
use facade_scenarios::*;

fn types(client: &mut McpTestClient, agent: &str, text: &str) -> Value {
    client.call("type_text", json!({ "agent": agent, "text": text }))
}

#[track_caller]
fn refused(answer: &Value) {
    assert_eq!(answer["reason"], "refused", "{answer}");
    let said = answer["message"].as_str().unwrap_or_default();
    assert!(
        said.contains("does not take input from other agents") && said.contains("--allow-takeover"),
        "{answer}"
    );
}

/// SEC-48: an agent's terminal takes no text and no keys from another agent, from itself or from
/// its creator, while messages, reading and a person's typing go on as before.
#[test]
fn other_agents_type_only_where_the_person_allowed_it() {
    let home = TestHome::new("takeover");
    let ada = home.start_named_fake("ada", &[]);
    let bob = home.start_named_fake("bob", &[]);
    let cy = home.start_takeover_fake("cy", &[]);
    let mut tools = McpTestClient::open_configured(&home, &ada.id);

    refused(&types(&mut tools, &bob.id, "typed by ada"));
    refused(&types(&mut tools, &ada.id, "typed by ada"));
    refused(&tools.call("press_keys", json!({ "agent": bob.id, "keys": ["Enter"] })));
    let typed = types(&mut tools, &cy.id, "typed by ada");
    assert_eq!(typed["status"], "success", "{typed}");
    assert!(wait_for_screen_text(&home, &cy.id, "typed by ada"));
    let read = tools.call("read_screen", json!({ "agent": bob.id }));
    assert_eq!(read["status"], "success", "{read}");
    assert!(!read.to_string().contains("typed by ada"), "{read}");

    let sent = tools.call(
        "send_message",
        json!({ "to": bob.id, "text": "sent by ada" }),
    );
    assert_eq!(sent["status"], "success", "{sent}");
    assert!(wait_for_screen_text(&home, &bob.id, "sent by ada"));
    home.run_facade_ok(&["type", &bob.id, "typed by the person"]);
    assert!(wait_for_screen_text(&home, &bob.id, "typed by the person"));

    // An agent cannot allow it for the agents it starts either.
    let started = tools.call(
        "start_agent",
        json!({ "cli": "fake", "name": "child", "folder": home.project }),
    );
    assert_eq!(started["status"], "success", "{started}");
    let child = started["data"]["id"].as_str().unwrap().to_owned();
    refused(&types(&mut tools, &child, "typed by ada"));
}

/// SEC-48: the choice is one run's. It outlives the daemon, and a resume without the option ends it.
#[test]
fn the_choice_outlives_the_daemon_and_ends_with_the_run() {
    let home = TestHome::new("takeoverrun");
    let ada = home.start_named_fake("ada", &[]);
    let bob = home.start_takeover_fake(
        "bob",
        &[("FAKECLI_SESSION", "55000000-0000-4000-8000-000000000021")],
    );
    home.kill_daemon();
    let mut tools = McpTestClient::open_configured(&home, &ada.id);
    let typed = types(&mut tools, &bob.id, "after the daemon");
    assert_eq!(typed["status"], "success", "{typed}");

    for (options, allowed) in [(&[][..], false), (&["--allow-takeover"][..], true)] {
        home.run_facade_ok(&["stop", &bob.id]);
        home.wait_for_agent_end("bob");
        let mut resume = vec!["resume", "-d"];
        resume.extend(options);
        resume.push(&bob.id);
        home.run_facade_ok(&resume);
        assert!(wait_for_screen_text(&home, &bob.id, "❯"));
        let answer = types(&mut tools, &bob.id, "after the resume");
        if allowed {
            assert_eq!(answer["status"], "success", "{answer}");
        } else {
            refused(&answer);
        }
    }
}

/// SEC-49: `parley type` run by an agent in its own shell is the agent's typing, and the agent
/// cannot start another with `--allow-takeover`.
#[cfg(unix)]
#[test]
fn a_command_an_agent_runs_acts_for_that_agent() {
    use std::os::unix::fs::PermissionsExt;

    let home = TestHome::new("takeovershell");
    let bob = home.start_named_fake("bob", &[]);
    let folder = home.path.join("agent-program");
    std::fs::create_dir_all(&folder).unwrap();
    let program = folder.join("facade-fakecli");
    let facade = test_binaries().facade.display();
    let said = folder.join("said");
    std::fs::write(
        &program,
        format!(
            "#!/bin/sh\n(\n  {facade} type {bob} 'typed from a shell'\n  \
             {facade} start -d --allow-takeover --name mallory fake\n  echo finished\n\
             ) >'{said}' 2>&1 </dev/null &\nexec '{fake}' \"$@\"\n",
            bob = bob.id,
            said = said.display(),
            fake = test_binaries().fakecli.display(),
        ),
    )
    .unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    let path = format!("{}:{}", folder.display(), home.path_with_test_programs());
    home.start_fake_with_path("eve", &path);

    let read = || std::fs::read_to_string(&said).unwrap_or_default();
    assert!(
        wait_until(secs(30), || read().contains("finished")),
        "{}",
        read()
    );
    let said = read();
    assert!(
        said.contains("does not take input from other agents"),
        "{said}"
    );
    assert!(
        said.contains("Only a person can use --allow-takeover"),
        "{said}"
    );
    assert!(!home.screen(&bob.id).contains("typed from a shell"));
    assert!(home.listed_agent("mallory").is_none());
}
