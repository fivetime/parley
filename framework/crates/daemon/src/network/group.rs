//! What a member of this machine's group may ask of it, and what it is told.
//!
//! A machine connected over SSH acts for the person who connected it and may ask anything. A
//! group member is another person's machine: it lists this machine's agents and sends them
//! messages, and nothing else (GROUP-74). Every check is made here, on the receiving machine,
//! against the machine the transport proved; nothing the member says about itself is taken.

use facade_base::api_v1::daemon::{
    AgentSend, AgentsTopic, ForwardParams, ForwardRequest, InternalAgentRecords,
    InternalCommandReply, InternalDeliverNotice, InternalEnsureRoute,
};
use facade_base::api_v1::{ErrorBody, Operation, Topic};
use serde_json::{Value, json};
use tokio::sync::mpsc;

use super::{TargetReply, caller_machine, wire};

/// The calls a member may make: read the agent list, send a message, and the three calls that
/// carry a message's outcome back or keep the path open.
const CALLS: [&str; 5] = [
    InternalAgentRecords::NAME,
    AgentSend::NAME,
    InternalDeliverNotice::NAME,
    InternalCommandReply::NAME,
    InternalEnsureRoute::NAME,
];

/// What an agent's record keeps for a member: who it is and whether it can take a message.
const SHOWN: [&str; 15] = [
    "reference",
    "address",
    "type",
    "name",
    "cli",
    "args",
    "cwd",
    "process",
    "created_at",
    "started_at",
    "root",
    "yolo",
    "state",
    "tools_state",
    "unreachable",
];

fn refused(message: &str) -> ErrorBody {
    wire::error("refused", message)
}

pub(super) fn not_passed_on() -> ErrorBody {
    refused("A request is not passed on to or from a machine of the group.")
}

/// GROUP-74, GROUP-75: admits a request from the member whose machine is `member`.
pub(super) fn admit(forward: &ForwardParams, member: &str) -> Result<(), ErrorBody> {
    if caller_machine(&forward.caller) != member {
        return Err(refused("A machine of the group can ask only for itself."));
    }
    if forward.route.len() != 1 {
        return Err(not_passed_on());
    }
    let allowed = match &forward.request {
        ForwardRequest::Call(call) => CALLS.contains(&call.op.as_str()),
        ForwardRequest::Watch(watch) => watch.topic == AgentsTopic::NAME,
    };
    if allowed {
        Ok(())
    } else {
        Err(refused(
            "A machine of the group can list this machine's agents and send them messages. It can do nothing else here.",
        ))
    }
}

/// GROUP-77: leaves of an agent's record what a member is shown.
fn trim_agent(agent: &mut Value) {
    let Some(fields) = agent.as_object_mut() else {
        return;
    };
    fields.retain(|name, _| SHOWN.contains(&name.as_str()));
    fields.insert("args".into(), json!([]));
    fields.insert("cwd".into(), json!(""));
}

/// Whether the record is of an agent on `local`.
fn held_here(agent: &Value, local: &str) -> bool {
    agent["reference"]["machine_id"] == local
}

fn trim_snapshot(value: &mut Value, local: &str) {
    match value {
        // The answer to `internal.agent_records`: one candidate for each agent.
        Value::Array(candidates) => {
            candidates.retain(|candidate| held_here(&candidate["agent"], local));
            for candidate in candidates {
                if let Some(fields) = candidate.as_object_mut() {
                    fields.remove("session_name");
                }
                trim_agent(&mut candidate["agent"]);
            }
        }
        // The first answer of the `agents` watch.
        Value::Object(snapshot) => {
            if let Some(Value::Array(agents)) = snapshot.get_mut("agents") {
                agents.retain(|agent| held_here(agent, local));
                agents.iter_mut().for_each(trim_agent);
            }
            // What this machine knows of the agents on other machines is not a member's.
            if snapshot.contains_key("machines") {
                snapshot.insert("machines".into(), json!([]));
            }
        }
        _ => {}
    }
}

/// A change of the `agents` watch, or nothing where it is about another machine.
fn trim_change(mut change: Value, local: &str) -> Option<Value> {
    match change["kind"].as_str() {
        Some("updated") if held_here(&change["agent"], local) => {
            trim_agent(&mut change["agent"]);
            Some(change)
        }
        Some("removed") if change["machine_id"] == local => Some(change),
        _ => None,
    }
}

/// GROUP-77: what goes back to a member holds this machine's agents alone, each without its
/// folder, arguments, screen title, session and last words.
pub(super) fn trim(reply: TargetReply, local: &str) -> TargetReply {
    match reply {
        TargetReply::Call(Ok(mut value)) => {
            trim_snapshot(&mut value, local);
            TargetReply::Call(Ok(value))
        }
        TargetReply::Call(error) => TargetReply::Call(error),
        TargetReply::Watch {
            mut snapshot,
            mut changes,
            view,
        } => {
            trim_snapshot(&mut snapshot, local);
            let (trimmed, shown) = mpsc::channel(16);
            let local = local.to_owned();
            tokio::spawn(async move {
                while let Some(change) = changes.recv().await {
                    let change = match change {
                        Ok(change) => match trim_change(change, &local) {
                            Some(change) => Ok(change),
                            None => continue,
                        },
                        Err(error) => Err(error),
                    };
                    if trimmed.send(change).await.is_err() {
                        break;
                    }
                }
            });
            TargetReply::Watch {
                snapshot,
                changes: shown,
                view,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use facade_base::api_v1::daemon::{AgentRef, CallParams, Caller, WatchParams};

    use super::*;

    const MEMBER: &str = "11111111-1111-4111-8111-111111111111";
    const LOCAL: &str = "22222222-2222-4222-8222-222222222222";
    const OTHER: &str = "33333333-3333-4333-8333-333333333333";

    fn from(machine: &str, route: &[&str], request: ForwardRequest) -> ForwardParams {
        ForwardParams {
            route: route.iter().map(|hop| hop.to_string()).collect(),
            caller: Caller::Terminal {
                machine_id: machine.to_owned(),
            },
            request,
            time_left_ms: None,
            from_name: None,
            start_result: None,
        }
    }

    fn call(op: &str) -> ForwardRequest {
        ForwardRequest::Call(CallParams {
            op: op.to_owned(),
            args: json!({}),
        })
    }

    fn watch(topic: &str) -> ForwardRequest {
        ForwardRequest::Watch(WatchParams {
            topic: topic.to_owned(),
            args: json!({}),
        })
    }

    /// GROUP-74: a member lists agents and sends messages; every other call and watch that
    /// crosses machines is refused, among them the ones that start, stop, type and read.
    #[test]
    fn a_member_lists_agents_and_sends_messages_and_nothing_else() {
        for op in CALLS {
            admit(&from(MEMBER, &[LOCAL], call(op)), MEMBER).unwrap();
        }
        admit(&from(MEMBER, &[LOCAL], watch("agents")), MEMBER).unwrap();

        let mut names = Vec::new();
        struct Names<'a>(&'a mut Vec<&'static str>);
        impl facade_base::api_v1::daemon::DaemonOperationVisitor for Names<'_> {
            fn operation<O: Operation>(&mut self, _: facade_base::api_v1::daemon::EntryAccess) {
                self.0.push(O::NAME);
            }
        }
        facade_base::api_v1::daemon::visit_operations(&mut Names(&mut names));
        assert!(names.contains(&"agent.start") && names.contains(&"agent.type"));
        for op in names.into_iter().filter(|op| !CALLS.contains(op)) {
            let error = admit(&from(MEMBER, &[LOCAL], call(op)), MEMBER).unwrap_err();
            assert_eq!(error.data.reason, "refused", "{op}");
        }
        for topic in ["attach", "attach.shell", "machines"] {
            admit(&from(MEMBER, &[LOCAL], watch(topic)), MEMBER).unwrap_err();
        }
    }

    /// GROUP-75: a member asks for itself and for this machine: a request in another machine's
    /// name, or one to pass on, is refused whatever it asks.
    #[test]
    fn a_member_asks_only_for_itself_and_only_this_machine() {
        let send = || call(AgentSend::NAME);
        admit(&from(OTHER, &[LOCAL], send()), MEMBER).unwrap_err();
        admit(&from(MEMBER, &[LOCAL, OTHER], send()), MEMBER).unwrap_err();
        admit(&from(MEMBER, &[], send()), MEMBER).unwrap_err();
        let agent = Caller::Agent {
            agent: AgentRef {
                machine_id: OTHER.into(),
                agent_id: "a1".into(),
            },
            root: AgentRef {
                machine_id: MEMBER.into(),
                agent_id: "a1".into(),
            },
            yolo: true,
        };
        let mut forward = from(MEMBER, &[LOCAL], send());
        forward.caller = agent;
        admit(&forward, MEMBER).unwrap_err();
    }

    fn agent(machine: &str) -> Value {
        json!({
            "reference": {"machine_id": machine, "agent_id": "a1"},
            "address": "a1", "type": "managed", "name": "alice", "cli": "claude",
            "args": ["--model", "x"], "cwd": "/home/someone/secret-project", "pid": 4321,
            "title": "fixing the payroll export", "process": "running",
            "created_at": "t", "started_at": "t", "root": {"machine_id": machine, "agent_id": "a1"},
            "yolo": false, "session": "abc", "state": "idle", "tools_state": "ready",
            "said": {"text": "the password is hunter2"}, "session_name": "payroll",
        })
    }

    /// GROUP-77: a member is shown who this machine's agents are, not where they work or what
    /// they said, and nothing of the agents this machine knows on other machines.
    #[test]
    fn a_member_is_shown_who_the_agents_are_and_no_more() {
        let records = json!([
            {"agent": agent(LOCAL), "has_rule": true, "session_name": "payroll"},
            {"agent": agent(OTHER), "has_rule": true},
        ]);
        let TargetReply::Call(Ok(shown)) = trim(TargetReply::Call(Ok(records)), LOCAL) else {
            panic!("a call's answer");
        };
        let text = shown.to_string();
        assert_eq!(shown.as_array().unwrap().len(), 1, "{text}");
        for hidden in [
            "secret-project",
            "payroll",
            "hunter2",
            "4321",
            "--model",
            "abc",
        ] {
            assert!(!text.contains(hidden), "{hidden} in {text}");
        }
        assert_eq!(shown[0]["agent"]["name"], "alice");
        assert_eq!(shown[0]["agent"]["cwd"], "");
        assert_eq!(shown[0]["has_rule"], true);
        // What is left still reads as an agent record.
        serde_json::from_value::<facade_base::api_v1::daemon::AgentInfo>(shown[0]["agent"].clone())
            .unwrap();

        let mut snapshot = json!({
            "agents": [agent(LOCAL), agent(OTHER)],
            "machines": [{"state": "synced", "machine_id": OTHER, "agents": [agent(OTHER)]}],
        });
        trim_snapshot(&mut snapshot, LOCAL);
        assert_eq!(snapshot["agents"].as_array().unwrap().len(), 1);
        assert_eq!(snapshot["machines"], json!([]));
        assert!(!snapshot.to_string().contains("hunter2"));

        let updated = |machine| json!({"kind": "updated", "agent": agent(machine)});
        let shown = trim_change(updated(LOCAL), LOCAL).unwrap();
        assert!(!shown.to_string().contains("hunter2"), "{shown}");
        assert!(trim_change(updated(OTHER), LOCAL).is_none());
        let removed = |machine| json!({"kind": "removed", "machine_id": machine, "agent_id": "a1", "cause": "removed"});
        assert!(trim_change(removed(LOCAL), LOCAL).is_some());
        assert!(trim_change(removed(OTHER), LOCAL).is_none());
        let sync =
            json!({"kind": "sync_updated", "machine": {"machine_id": OTHER, "state": "synced"}});
        assert!(trim_change(sync, LOCAL).is_none());
    }
}
