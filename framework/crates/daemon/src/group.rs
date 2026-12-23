//! This machine's group: the calls a local terminal makes about it, and the member that
//! answers other members while the daemon runs.

use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use facade_base::api_v1::{self, ErrorBody, daemon as wire};
use facade_group::{
    code::{CodeError, JoinCode},
    node::{INVITATION_LIMIT, Node, Refusal, Relays},
    roster::Member,
    state::Membership,
};

use crate::{Daemon, api, blocking_in_place};
use wire::Caller;

/// The group member of this daemon, started when first needed.
pub(crate) struct Group {
    folder: PathBuf,
    node: tokio::sync::Mutex<Option<Node>>,
    /// The latest moment to which this machine's invitation may be held.
    inviting: std::sync::Mutex<Option<Instant>>,
}

fn failed(error: anyhow::Error) -> ErrorBody {
    let reason = match error.downcast_ref::<Refusal>() {
        Some(_) => "refused",
        None => "unavailable",
    };
    api::error(reason, format!("{error:#}"))
}

impl Group {
    pub(crate) fn new(framework: &Path) -> Self {
        Self {
            folder: framework.to_owned(),
            node: tokio::sync::Mutex::new(None),
            inviting: std::sync::Mutex::new(None),
        }
    }

    /// Whether this machine has a saved membership, without touching the network.
    pub(crate) fn is_member(&self) -> bool {
        self.folder.join("group.json").exists()
    }

    /// Starts the member from its saved file where it does not run yet.
    async fn started<'a>(&self, node: &'a mut Option<Node>) -> Result<Option<&'a Node>, ErrorBody> {
        if node.is_none() {
            let saved = blocking_in_place(|| Membership::load(&self.folder)).map_err(|error| {
                api::error(
                    "unavailable",
                    format!("Could not read the saved group: {error}"),
                )
            })?;
            if let Some(membership) = saved {
                *node = Some(
                    Node::start(&self.folder, membership)
                        .await
                        .map_err(failed)?,
                );
            }
        }
        Ok(node.as_ref())
    }

    /// Makes this machine reachable for its group as the daemon starts.
    pub(crate) async fn start_saved(&self) -> Result<bool, ErrorBody> {
        let mut node = self.node.lock().await;
        Ok(self.started(&mut node).await?.is_some())
    }
}

/// For how long an invitation stands without the command that opened it asking again.
const INVITATION_HOLD: Duration = Duration::from_secs(20);

fn members(node: Option<&Node>) -> Vec<wire::GroupMember> {
    let Some(node) = node else { return Vec::new() };
    let members: Vec<Member> = node.members();
    let name_of = |key| {
        members
            .iter()
            .find(|m| m.key == key)
            .map(|m| m.name.clone())
    };
    members
        .iter()
        .map(|member| wire::GroupMember {
            machine_id: member.machine_id.clone(),
            name: member.name.clone(),
            key: member.key.to_string(),
            local: member.key == node.key(),
            invited_by: (member.issuer != member.key)
                .then(|| name_of(member.issuer).unwrap_or_else(|| "a member that left".to_owned())),
        })
        .collect()
}

fn relays() -> Result<Relays, ErrorBody> {
    let settings =
        facade_base::settings::read().map_err(|problem| api::error("refused", problem))?;
    match settings.group_relay {
        None => Ok(Relays::Public),
        Some(relay) => relay.parse().map(Relays::At).map_err(|_| {
            api::error(
                "refused",
                format!("group_relay in the settings is not a relay address: {relay}"),
            )
        }),
    }
}

impl Daemon {
    /// Answers a call about the group, or hands back a call that is about something else.
    pub(crate) async fn group_call(
        &self,
        caller: &Caller,
        forwarded: bool,
        call: wire::DaemonCall,
    ) -> Result<Result<crate::service::CallResult, ErrorBody>, wire::DaemonCall> {
        use wire::DaemonCall::*;
        if !matches!(
            call,
            GroupStatus(_) | GroupInvite(_) | GroupEndInvitation(_) | GroupJoin(_) | GroupLeave(_)
        ) {
            return Err(call);
        }
        // GROUP-50: only a person at this machine decides about its group.
        let local_person = !forwarded
            && caller.machine_id() == self.machine_id
            && matches!(caller, Caller::Terminal { .. } | Caller::Ide { .. });
        if !local_person {
            return Ok(Err(api::error(
                "refused",
                "Only a person at this machine can manage its group",
            )));
        }
        use crate::service::CallResult;
        Ok(match call {
            GroupStatus(args) => self
                .group_status(args.hold_invitation)
                .await
                .map(CallResult::serialized),
            GroupInvite(_) => self.group_invite().await.map(CallResult::serialized),
            GroupEndInvitation(_) => self
                .group_end_invitation()
                .await
                .map(CallResult::serialized),
            GroupJoin(args) => self
                .group_join(&args.code)
                .await
                .map(CallResult::serialized),
            GroupLeave(_) => self.group_leave().await.map(CallResult::serialized),
            _ => unreachable!("checked above"),
        })
    }

    async fn group_status(&self, hold: bool) -> Result<wire::GroupStatusResult, ErrorBody> {
        let mut node = self.group.node.lock().await;
        let node = self.group.started(&mut node).await?;
        // GROUP-52: the invitation stands while its command asks, and never past its limit.
        let limit = *self.group.inviting.lock().unwrap();
        let left = limit.and_then(|limit| limit.checked_duration_since(Instant::now()));
        if let (true, Some(node), Some(left)) = (hold, node, left) {
            node.hold_invitation(INVITATION_HOLD.min(left));
        }
        let standing = node.and_then(Node::invitation_left).and(left);
        Ok(wire::GroupStatusResult {
            members: members(node),
            inviting_seconds: standing.map(|left| left.as_secs().max(1)),
        })
    }

    async fn group_invite(&self) -> Result<wire::GroupInviteResult, ErrorBody> {
        let mut node = self.group.node.lock().await;
        let founded = self.group.started(&mut node).await?.is_none();
        if founded {
            let name = self.network.local_hello().name;
            let relays = relays()?;
            let found = Node::found(&self.group.folder, &self.machine_id, &name, &relays);
            *node = Some(found.await.map_err(failed)?);
        }
        let member = node.as_ref().expect("started or founded");
        let code = member.invite(INVITATION_HOLD).await.map_err(failed)?;
        *self.group.inviting.lock().unwrap() = Some(Instant::now() + INVITATION_LIMIT);
        Ok(wire::GroupInviteResult {
            code: code.to_string(),
            seconds: INVITATION_LIMIT.as_secs(),
            founded,
            members: members(Some(member)),
        })
    }

    async fn group_end_invitation(&self) -> Result<api_v1::EmptyResult, ErrorBody> {
        if let Some(node) = self.group.node.lock().await.as_ref() {
            node.end_invitation();
        }
        *self.group.inviting.lock().unwrap() = None;
        Ok(api_v1::EmptyResult {})
    }

    async fn group_join(&self, code: &str) -> Result<wire::GroupJoinResult, ErrorBody> {
        let code: JoinCode = code
            .parse()
            .map_err(|error: CodeError| ErrorBody::invalid_argument(error.to_string()))?;
        let mut node = self.group.node.lock().await;
        if self.group.started(&mut node).await?.is_some() {
            return Err(api::error(
                "refused",
                "This machine is already in a group. Run 'parley leave' first to join another.",
            ));
        }
        let name = self.network.local_hello().name;
        let joined = Node::join(&self.group.folder, &code, &self.machine_id, &name);
        *node = Some(joined.await.map_err(failed)?);
        Ok(wire::GroupJoinResult {
            members: members(node.as_ref()),
        })
    }

    async fn group_leave(&self) -> Result<wire::GroupLeaveResult, ErrorBody> {
        let mut node = self.group.node.lock().await;
        if self.group.started(&mut node).await?.is_none() {
            return Err(api::error("refused", "This machine is in no group."));
        }
        let member = node.take().expect("started");
        let others = member.members().len().saturating_sub(1) as u32;
        *self.group.inviting.lock().unwrap() = None;
        let told = member.leave().await.map_err(failed)? as u32;
        Ok(wire::GroupLeaveResult {
            members: others,
            told,
        })
    }
}

/// How long the daemon gives the saved member to start before it goes on without it.
pub(crate) const START_PATIENCE: Duration = Duration::from_secs(20);
