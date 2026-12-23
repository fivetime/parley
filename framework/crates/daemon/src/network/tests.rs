use facade_base::api_v1::daemon::SshTransport;
use facade_base::api_v1::{MachineMessage, Response};
use tokio::io::{BufReader, duplex, split};

use super::*;

fn machine(name: &str, id: u32) -> (Network, mpsc::UnboundedReceiver<Event>) {
    let (events, receiver) = mpsc::unbounded_channel();
    let network = Network::new(
        ConnectedMachine {
            machine_id: format!("{id:08x}-0000-4000-8000-000000000000"),
            boot_id: format!("{id:08x}-0000-4000-8000-000000000001"),
            name: name.into(),
            build: "test".into(),
            ssh_cleans_processes: None,
        },
        None,
        events,
    );
    (network, receiver)
}

fn foreground(destination: &str) -> Origin {
    Origin::Front(FrontConnection {
        transport: MachineTransport::Ssh(SshTransport {
            ssh_destination: destination.into(),
            ssh_args: vec![destination.into()],
            remote_home: None,
        }),
        expected_machine_id: None,
        kind: ConnectionKind::Temporary,
    })
}

fn activate(
    local: &Network,
    remote: &Network,
    origin: Origin,
) -> (Registered, mpsc::UnboundedReceiver<Output>) {
    let greeting = MachineGreeting {
        machine: remote.local_hello(),
        api_version: ApiVersion::MIN,
        foreground: true,
    };
    let (link, output) = local
        .reserve(greeting, origin, advertise::encode(remote.machines()))
        .unwrap();
    link.activate().unwrap();
    (link, output)
}

fn mirror(link: &Registered, remote: &Network) {
    link.network
        .replace_table(
            link.id,
            serde_json::to_value(advertise::encode(remote.machines())).unwrap(),
        )
        .unwrap();
}

fn direct(local: &Network, remote: &Network) -> Option<Arc<Peer>> {
    let remote_id = remote.local_hello().machine_id;
    local.0.state.lock().unwrap().direct(&remote_id).cloned()
}

/// NET-4. Delayed consumers must get the name and saved path from the same publication.
#[tokio::test]
async fn a_route_event_keeps_its_own_names_and_remembered_paths() {
    let (local, mut events) = machine("local", 1);
    let (peer, _) = machine("old-name", 2);
    let (old_hop, _) = machine("old-hop", 3);
    let (new_hop, _) = machine("new-hop", 4);
    let peer_id = peer.local_hello().machine_id;
    let old_path = vec![old_hop.local_hello().machine_id, peer_id.clone()];
    let new_path = vec![new_hop.local_hello().machine_id, peer_id.clone()];
    local.remember_route(peer_id.clone(), old_path.clone());
    let (link, _output) = activate(&local, &peer, Origin::Incoming);

    local.remember_route(peer_id.clone(), new_path.clone());
    peer.rename_local("new-name".into());
    mirror(&link, &peer);

    let versions: Vec<_> = std::iter::from_fn(|| events.try_recv().ok())
        .filter_map(|event| {
            let Event::RoutesChanged {
                machines,
                remembered_routes,
                ..
            } = event
            else {
                return None;
            };
            let peer = machines.into_iter().find(|row| row.machine_id == peer_id)?;
            Some((peer.name, remembered_routes[&peer_id].clone()))
        })
        .collect();
    assert_eq!(
        versions,
        [("old-name".into(), old_path), ("new-name".into(), new_path)]
    );
}

/// NET-4. Only a complete table from the edge's owner can retire a remembered path.
#[tokio::test]
async fn a_partial_machine_table_cannot_retire_remembered_paths() {
    let (local, mut events) = machine("local", 1);
    let (middle, _) = machine("middle", 2);
    let (previous, _) = machine("previous", 3);
    let (behind, _) = machine("behind", 4);
    let (unseen, _) = machine("unseen", 5);
    let middle_id = middle.local_hello().machine_id;
    let previous_id = previous.local_hello().machine_id;
    let behind_id = behind.local_hello().machine_id;
    let unseen_id = unseen.local_hello().machine_id;
    let paths = BTreeMap::from([
        (
            previous_id.clone(),
            vec![middle_id.clone(), previous_id.clone()],
        ),
        (
            behind_id.clone(),
            vec![middle_id.clone(), previous_id.clone(), behind_id.clone()],
        ),
        (
            unseen_id.clone(),
            vec![middle_id.clone(), unseen_id.clone()],
        ),
    ]);
    for (id, path) in &paths {
        local.remember_route(id.clone(), path.clone());
    }
    // Before the first hop is authenticated, nothing can disprove even the unseen edge.
    local.rename_local("renamed".into());
    assert_eq!(local.0.state.lock().unwrap().remembered_routes, paths);

    for (id, name) in [(&previous_id, "previous"), (&unseen_id, "unseen")] {
        middle.restore_saved_ssh(
            SavedSsh {
                config: crate::SavedConnection {
                    machine_id: id.clone(),
                    ssh_destination: name.into(),
                    remote_home: None,
                },
                argv: vec![name.into()],
                reader: None,
            },
            Some(name.into()),
        );
    }
    let (link, _output) = activate(&local, &middle, Origin::Incoming);
    let (other_link, _other_output) = activate(&local, &middle, foreground("middle"));
    assert_eq!(local.0.state.lock().unwrap().remembered_routes, paths);
    assert!(middle.remove_saved(&previous_id));

    let full = serde_json::to_value(advertise::encode(middle.machines())).unwrap();
    let mut missing_field = full.clone();
    let owner = missing_field["machines"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|row| row["machine_id"] == middle_id)
        .unwrap();
    owner.as_object_mut().unwrap().remove("connections");
    let mut missing_owner = full.clone();
    missing_owner["machines"]
        .as_array_mut()
        .unwrap()
        .retain(|row| row["machine_id"] != middle_id);
    for partial in [missing_field, missing_owner] {
        assert!(local.replace_table(link.id, partial).is_err());
        assert_eq!(local.0.state.lock().unwrap().remembered_routes, paths);
    }

    local.replace_table(link.id, full.clone()).unwrap();
    assert_eq!(local.0.state.lock().unwrap().remembered_routes, paths);
    local.replace_table(other_link.id, full).unwrap();
    let remaining = BTreeMap::from([(unseen_id.clone(), paths[&unseen_id].clone())]);
    assert_eq!(local.0.state.lock().unwrap().remembered_routes, remaining);
    let retired: Vec<_> = std::iter::from_fn(|| events.try_recv().ok())
        .filter_map(|event| match event {
            Event::RoutesChanged { retired_routes, .. } => Some(retired_routes),
            _ => None,
        })
        .flatten()
        .collect();
    assert_eq!(retired, [previous_id, behind_id]);
}

/// NET-55: the cold send's reply crosses the link before the initial agents watch is sent.
#[tokio::test(start_paused = true)]
async fn the_first_send_answers_before_the_agents_watch() {
    let (local, _) = machine("local", 1);
    let (remote, _) = machine("remote", 2);
    let target = remote.local_hello().machine_id;
    let (link, output) = activate(&local, &remote, Origin::Incoming);
    let (session, tester) = duplex(4096);
    let (read, write) = split(session);
    let (tester_read, mut tester_write) = split(tester);
    let mut frames = Reader::new(BufReader::new(tester_read));
    let running = tokio::spawn(async move {
        link.run(Reader::new(BufReader::new(read)), write, output)
            .await
            .unwrap();
    });

    let watch = ForwardParams {
        route: Vec::new(),
        caller: Caller::Terminal {
            machine_id: local.local_hello().machine_id,
        },
        request: ForwardRequest::Watch(daemon::WatchParams {
            topic: daemon::AgentsTopic::NAME.into(),
            args: serde_json::json!({}),
        }),
        time_left_ms: None,
        from_name: None,
        start_result: None,
    };
    let call = ForwardParams {
        request: ForwardRequest::Call(facade_base::api_v1::CallParams {
            op: "agent.send".into(),
            args: serde_json::json!({
                "to": { "machine_id": target, "agent_id": "a1" },
                "text": "hello",
                "wait_for": "delivery",
            }),
        }),
        ..watch.clone()
    };
    let agents = {
        let local = local.clone();
        let target = target.clone();
        tokio::spawn(async move { local.watch_with_receipt(&target, watch, None).await })
    };
    tokio::task::yield_now().await;
    let send = tokio::spawn(async move { local.call_with_receipt(&target, call, None).await });

    tokio::time::timeout(Duration::from_secs(5), async {
        let MachineMessage::Request(table) = frames.next().await.unwrap().unwrap() else {
            panic!("expected the initial topology announcement");
        };
        assert_eq!(table.method, methods::ADVERTISE);
        let MachineMessage::Request(request) = frames.next().await.unwrap().unwrap() else {
            panic!("expected the foreground send");
        };
        assert_eq!(request.method, methods::FORWARD);
        assert_eq!(request.params["params"]["op"], "agent.send");
        assert!(
            tokio::time::timeout(Duration::from_millis(100), frames.next())
                .await
                .is_err(),
            "the agents watch must wait while the send is delivering"
        );
        wire::send(
            &mut tester_write,
            &Response::ok(request.id.unwrap(), EmptyResult {}),
        )
        .await
        .unwrap();
        send.await.unwrap().unwrap();

        let reply = tokio::time::timeout(Duration::from_millis(100), frames.next())
            .await
            .expect("the watch must start before the grace limit after a reply");
        let MachineMessage::Request(request) = reply.unwrap().unwrap() else {
            panic!("expected the agents watch after the send reply");
        };
        assert_eq!(request.method, methods::FORWARD);
        assert_eq!(request.params["params"]["topic"], "agents");
        let id = request.id.unwrap();
        wire::send(
            &mut tester_write,
            &Response::ok(
                id,
                daemon::ForwardWatchResult {
                    watch: id,
                    snapshot: serde_json::json!({ "agents": [], "machines": [] }),
                    view: None,
                },
            ),
        )
        .await
        .unwrap();
        drop(agents.await.unwrap().unwrap());
        let MachineMessage::Request(unwatch) = frames.next().await.unwrap().unwrap() else {
            panic!("expected the agents watch to close");
        };
        assert_eq!(unwatch.method, methods::UNWATCH);
    })
    .await
    .unwrap();
    drop((frames, tester_write));
    running.await.unwrap();
}

#[tokio::test]
async fn reconnect_does_not_route_to_a_disconnected_stream() {
    for standby_destination in [None, Some("standby")] {
        let (local, _) = machine("local", 1);
        let (remote, _) = machine("remote", 2);
        let (original, _stalled_stream) = activate(&local, &remote, foreground("primary"));
        let (incoming, _) = activate(&remote, &local, Origin::Incoming);
        mirror(&original, &remote);

        let standby = standby_destination.map(|destination| {
            let (link, output) = activate(&local, &remote, foreground(destination));
            let (incoming, _) = activate(&remote, &local, Origin::Incoming);
            (link, output, incoming)
        });

        // Shut only the peer's end, as when the local SSH process still holds its old pipe open.
        drop(incoming);
        if let Some((link, _, _)) = &standby {
            mirror(link, &remote);
        }
        let (replacement, _stream) = activate(&local, &remote, foreground("primary"));
        let current = direct(&local, &remote).unwrap();
        assert!(
            !Arc::ptr_eq(&current, &original.peer),
            "the route should leave the disconnected stream with standby {standby_destination:?}"
        );
        drop(replacement);
        if let Some((link, _, _)) = &standby {
            let fallback = direct(&local, &remote).unwrap();
            assert!(Arc::ptr_eq(&fallback, &link.peer));
        }
        drop(standby);
        assert!(direct(&local, &remote).is_none());
    }
}

#[tokio::test]
async fn a_new_incoming_session_routes_ahead_of_an_earlier_silent_one() {
    let (local, _) = machine("local", 1);
    let (remote, _) = machine("remote", 2);
    // The earlier session stops answering without closing, as after a network cut that also
    // dropped the peer's goodbye.
    let (earlier, _silent_stream) = activate(&local, &remote, Origin::Incoming);
    assert!(Arc::ptr_eq(
        &direct(&local, &remote).unwrap(),
        &earlier.peer
    ));

    let (replacement, _stream) = activate(&local, &remote, Origin::Incoming);
    let current = direct(&local, &remote).unwrap();
    assert!(
        Arc::ptr_eq(&current, &replacement.peer),
        "the route should use the session that just opened"
    );
    drop(replacement);
    assert!(
        direct(&local, &remote).is_none(),
        "the silent session stays out of the routes until it answers"
    );
}

#[tokio::test]
async fn a_parallel_foreground_link_remains_a_fallback_after_its_reply() {
    let (local, mut events) = machine("local", 1);
    let (remote, _) = machine("remote", 2);
    let (original, output) = activate(&local, &remote, foreground("primary"));
    let (_incoming, _) = activate(&remote, &local, Origin::Incoming);
    mirror(&original, &remote);
    let first_peer = original.peer.clone();
    let (session, tester) = duplex(4096);
    let (read, write) = split(session);
    let (tester_read, mut tester_write) = split(tester);
    let session = tokio::spawn(async move {
        original
            .run(Reader::new(BufReader::new(read)), write, output)
            .await
            .unwrap();
    });

    let (parallel, _stream) = activate(&local, &remote, foreground("primary"));
    let selected = direct(&local, &remote).unwrap();
    assert!(Arc::ptr_eq(&selected, &parallel.peer));

    tokio::time::timeout(Duration::from_secs(5), async {
        let mut frames = Reader::new(BufReader::new(tester_read));
        let id = loop {
            let frame = frames.next().await.unwrap().unwrap();
            if let MachineMessage::Request(request) = frame
                && request.method == methods::FORWARD
                && let Some(id) = request.id
            {
                assert_eq!(request.params["params"]["op"], "internal.ensure_route");
                assert_eq!(request.params["params"]["args"]["wake"], false);
                break id;
            }
        };
        wire::send(&mut tester_write, &Response::ok(id, EmptyResult {}))
            .await
            .unwrap();
        drop(parallel);
        loop {
            let fallback = direct(&local, &remote);
            if fallback
                .as_ref()
                .is_some_and(|peer| Arc::ptr_eq(peer, &first_peer))
            {
                break;
            }
            events.recv().await.unwrap();
        }
    })
    .await
    .unwrap();
    drop(tester_write);
    session.await.unwrap();
}

type Running = tokio::task::JoinHandle<Result<(), ErrorBody>>;

/// A group session between two networks over a stream in memory, `a` opening it. Each names
/// the other as the group's roster would.
fn group_session(a: &Network, b: &Network) -> (Running, Running) {
    let (near, far) = duplex(1 << 16);
    let run = |local: &Network, remote: &Network, stream, opened| {
        let (local, member) = (
            local.clone(),
            GroupMember {
                machine_id: remote.local_hello().machine_id,
                key: format!("key-of-{}", remote.local_hello().name),
            },
        );
        let (read, write) = split(stream);
        tokio::spawn(async move {
            local
                .group_session(member, opened, BufReader::new(read), write)
                .await
        })
    };
    (run(a, b, near, true), run(b, a, far, false))
}

async fn until(what: &str, mut holds: impl FnMut() -> bool) {
    for _ in 0..500 {
        if holds() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("never: {what}");
}

fn ids(machines: &[MachineInfo]) -> BTreeSet<String> {
    machines.iter().map(|row| row.name.clone()).collect()
}

fn names(names: &[&str]) -> BTreeSet<String> {
    names.iter().map(|name| name.to_string()).collect()
}

fn told(network: &Network, origin: &Origin) -> BTreeSet<String> {
    ids(&network.0.state.lock().unwrap().table_for(origin).machines)
}

fn asks(from: &Network, op: &str, args: Value) -> ForwardParams {
    ForwardParams {
        route: Vec::new(),
        caller: Caller::Terminal {
            machine_id: from.local_hello().machine_id,
        },
        request: ForwardRequest::Call(facade_base::api_v1::CallParams {
            op: op.into(),
            args,
        }),
        time_left_ms: None,
        from_name: None,
        start_result: None,
    }
}

/// GROUP-70, GROUP-72, GROUP-73: a group member and this machine learn of each other and of
/// nothing else: not of the machines either has connected over SSH, whatever the member's
/// table holds. A machine connected over SSH is not told of the group's machines.
#[tokio::test]
async fn a_group_member_and_this_machine_learn_of_each_other_alone() {
    let (local, _local_events) = machine("local", 1);
    let (devbox, _) = machine("devbox", 2);
    let (member, _member_events) = machine("member", 3);
    let (theirs, _) = machine("theirs", 4);
    let _ssh = activate(&local, &devbox, Origin::Incoming);
    let _their_ssh = activate(&member, &theirs, Origin::Incoming);
    let _sessions = group_session(&local, &member);
    until("the session opens", || {
        ids(&local.machines()).contains("member") && ids(&member.machines()).contains("local")
    })
    .await;

    assert_eq!(
        ids(&local.machines()),
        names(&["local", "devbox", "member"])
    );
    assert_eq!(
        ids(&member.machines()),
        names(&["member", "theirs", "local"])
    );
    assert_eq!(told(&local, &Origin::Incoming), names(&["local", "devbox"]));
    let to_member = Origin::Group { key: "k".into() };
    assert_eq!(told(&local, &to_member), names(&["local"]));
    let state = local.0.state.lock().unwrap();
    let own = &state.table_for(&to_member).machines[0];
    assert!(own.connections.is_empty(), "{own:?}");
    assert_eq!(
        state.group_links(),
        BTreeSet::from([member.local_hello().machine_id])
    );
}

/// GROUP-71: a machine that is also connected over SSH is reached that way, with all a person
/// may do there, and stays visible to the other machines connected over SSH.
#[tokio::test]
async fn a_machine_connected_over_ssh_is_not_reached_through_the_group() {
    let (local, _local_events) = machine("local", 1);
    let (member, _member_events) = machine("member", 3);
    let member_id = member.local_hello().machine_id;
    let _sessions = group_session(&local, &member);
    until("the session opens", || {
        ids(&local.machines()).contains("member")
    })
    .await;
    assert_eq!(told(&local, &Origin::Incoming), names(&["local"]));

    let (ssh, _output) = activate(&local, &member, Origin::Incoming);
    let state = local.0.state.lock().unwrap();
    let (route, _) = state.route(&member_id).expect("a route to the member");
    assert!(Arc::ptr_eq(route, &ssh.peer), "the SSH session carries it");
    assert_eq!(
        ids(&state.table_for(&Origin::Incoming).machines),
        names(&["local", "member"])
    );
}

/// GROUP-70: the machine at the other end has to be the one the member's key was admitted
/// for. Another machine holding that key gets no session.
#[tokio::test]
async fn a_member_that_is_another_machine_than_admitted_gets_no_session() {
    let (local, _local_events) = machine("local", 1);
    let (member, _member_events) = machine("member", 3);
    let (near, far) = duplex(1 << 16);
    let (read, write) = split(near);
    let admitted = GroupMember {
        machine_id: "00000009-0000-4000-8000-000000000000".into(),
        key: "k".into(),
    };
    let answering = {
        let local = local.clone();
        tokio::spawn(async move {
            local
                .group_session(admitted, false, BufReader::new(read), write)
                .await
        })
    };
    let (read, write) = split(far);
    let known = GroupMember {
        machine_id: local.local_hello().machine_id,
        key: "k".into(),
    };
    let _opening = tokio::spawn(async move {
        member
            .group_session(known, true, BufReader::new(read), write)
            .await
    });
    let error = answering.await.unwrap().unwrap_err();
    assert_eq!(error.data.reason, "refused", "{error:?}");
    assert_eq!(ids(&local.machines()), names(&["local"]));
}

/// GROUP-74, GROUP-75, GROUP-77: over a real session a member reads the agent list, trimmed,
/// and is refused what it may not ask. Nothing is passed on to a member for another machine.
#[tokio::test]
async fn a_member_gets_the_agent_list_and_no_other_operation() {
    let (local, _local_events) = machine("local", 1);
    let (devbox, _) = machine("devbox", 2);
    let (member, _member_events) = machine("member", 3);
    let (local_id, member_id) = (
        local.local_hello().machine_id,
        member.local_hello().machine_id,
    );
    let asked = Arc::new(Mutex::new(Vec::new()));
    let (seen, here) = (asked.clone(), local_id.clone());
    local.set_target(move |request| {
        let ForwardRequest::Call(call) = &request.forward.request else {
            return false;
        };
        seen.lock().unwrap().push(call.op.clone());
        let agent = |machine: &str| {
            serde_json::json!({"agent": {
                "reference": {"machine_id": machine, "agent_id": "a1"},
                "name": "alice", "cwd": "/home/someone/secret", "args": ["--x"],
            }, "has_rule": true})
        };
        let _ = request.reply.send(TargetReply::Call(Ok(serde_json::json!([
            agent(&here),
            agent("00000009-0000-4000-8000-000000000000"),
        ]))));
        true
    });
    let (ssh, _output) = activate(&local, &devbox, Origin::Incoming);
    let _sessions = group_session(&member, &local);
    until("the session opens", || {
        ids(&member.machines()).contains("local")
    })
    .await;

    let records = asks(
        &member,
        "internal.agent_records",
        serde_json::json!({"active": true}),
    );
    let (listed, _) = member
        .call_with_receipt(&local_id, records, None)
        .await
        .unwrap();
    assert_eq!(listed.as_array().unwrap().len(), 1, "{listed}");
    assert_eq!(listed[0]["agent"]["name"], "alice");
    assert_eq!(listed[0]["agent"]["cwd"], "");
    assert!(!listed.to_string().contains("secret"), "{listed}");

    for (op, args) in [
        ("agent.start", serde_json::json!({"cli": "claude"})),
        ("agent.stop", serde_json::json!({"targets": []})),
        ("agent.type", serde_json::json!({})),
        ("agent.screen", serde_json::json!({})),
        ("daemon.status", serde_json::json!({})),
        ("internal.resume_records", serde_json::json!({})),
    ] {
        let failure = member
            .call_with_receipt(&local_id, asks(&member, op, args), None)
            .await
            .unwrap_err();
        let error: ErrorBody = failure.into();
        assert_eq!(error.data.reason, "refused", "{op}: {error:?}");
        assert!(error.message.contains("can do nothing else here"), "{op}");
    }
    assert_eq!(*asked.lock().unwrap(), ["internal.agent_records"]);

    // devbox, connected over SSH, asks this machine to pass a request on to the member.
    let mut passing = asks(
        &devbox,
        "internal.agent_records",
        serde_json::json!({"active": true}),
    );
    passing.route = vec![local_id, member_id];
    let refused = local
        .receive(
            ssh.id,
            passing,
            Instant::now(),
            None,
            watch::channel(false).1,
            session::RequestRoute::Ordinary(None),
        )
        .await;
    let Err(error) = refused else {
        panic!("passed on");
    };
    assert_eq!(error.data.reason, "refused", "{error:?}");
    assert!(error.message.contains("not passed on"), "{error:?}");
}

/// GROUP-79: a member that starts again is the same machine in a new boot. Its session takes
/// the place of the one the earlier boot left behind and is not taken for a second machine.
#[tokio::test]
async fn a_member_s_new_boot_takes_the_place_of_its_earlier_one() {
    let (local, _local_events) = machine("local", 1);
    let (member, _member_events) = machine("member", 3);
    let earlier = group_session(&member, &local);
    until("the session opens", || {
        ids(&local.machines()).contains("member")
    })
    .await;

    let (events, _again_events) = mpsc::unbounded_channel();
    let mut hello = member.local_hello();
    hello.boot_id = "00000003-0000-4000-8000-000000000002".into();
    let again = Network::new(hello.clone(), None, events);
    let _later = group_session(&again, &local);
    until("the new boot is the member", || {
        local
            .machines()
            .iter()
            .any(|row| row.boot_id.as_deref() == Some(hello.boot_id.as_str()))
    })
    .await;
    assert_eq!(local.0.state.lock().unwrap().links.len(), 1);
    // The earlier session ended on this machine without its other end having said anything.
    assert!(earlier.1.await.unwrap().is_ok());
}
