//! This machine's group: the calls a local terminal makes about it, and the member that
//! answers other members while the daemon runs.

use std::{
    collections::{BTreeSet, HashMap, HashSet},
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

use facade_base::api_v1::{self, ErrorBody, daemon as wire};
use facade_group::{
    PublicKey,
    code::{CodeError, JoinCode},
    node::{Event, INVITATION_LIMIT, Node, Refusal, Relays, Session},
    roster::Member,
    state::Membership,
};
use tokio::{
    io::BufReader,
    sync::{broadcast, watch},
    task::{AbortHandle, JoinSet},
};

use crate::{
    Daemon, api, blocking_in_place,
    network::{GroupMember, Network},
};
use wire::Caller;

/// The group member of this daemon, started when first needed.
pub(crate) struct Group {
    folder: PathBuf,
    network: Network,
    node: tokio::sync::Mutex<Option<Arc<Node>>>,
    /// What keeps the sessions with the other members, while the member runs.
    sessions: std::sync::Mutex<Option<Keeper>>,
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
    pub(crate) fn new(framework: &Path, network: Network) -> Self {
        Self {
            folder: framework.to_owned(),
            network,
            node: tokio::sync::Mutex::new(None),
            sessions: std::sync::Mutex::new(None),
            inviting: std::sync::Mutex::new(None),
        }
    }

    /// Whether this machine has a saved membership, without touching the network.
    pub(crate) fn is_member(&self) -> bool {
        self.folder.join("group.json").exists()
    }

    /// Starts the member from its saved file where it does not run yet.
    async fn started<'a>(
        &self,
        node: &'a mut Option<Arc<Node>>,
    ) -> Result<Option<&'a Node>, ErrorBody> {
        if node.is_none() {
            let saved = blocking_in_place(|| Membership::load(&self.folder)).map_err(|error| {
                api::error(
                    "unavailable",
                    format!("Could not read the saved group: {error}"),
                )
            })?;
            if let Some(membership) = saved {
                let started = Node::start(&self.folder, membership)
                    .await
                    .map_err(failed)?;
                self.run(node, started);
            }
        }
        Ok(node.as_deref())
    }

    /// Keeps `started` as this machine's member and its sessions with the other members.
    fn run(&self, node: &mut Option<Arc<Node>>, started: Node) {
        let started = Arc::new(started);
        *self.sessions.lock().unwrap() = Some(Keeper::start(started.clone(), self.network.clone()));
        *node = Some(started);
    }

    /// Ends the sessions with the other members.
    fn stop(&self) {
        self.sessions.lock().unwrap().take();
    }

    /// Ends the sessions and tells the members' machines that this one stops answering.
    pub(crate) async fn close(&self) {
        self.stop();
        let node = self.node.lock().await.take();
        if let Some(node) = node {
            let _ = tokio::time::timeout(Duration::from_secs(2), node.close()).await;
        }
    }

    /// GROUP-78: waits, in the first moments after the member started, until it has a session
    /// with every member that answered, so that a command given to a daemon that just started
    /// sees the group and not an empty list.
    pub(crate) async fn settled(&self) {
        if !self.is_member() {
            return;
        }
        {
            let mut node = self.node.lock().await;
            if !matches!(self.started(&mut node).await, Ok(Some(_))) {
                return;
            }
        }
        let Some(progress) = self
            .sessions
            .lock()
            .unwrap()
            .as_ref()
            .map(|keeper| keeper.progress.clone())
        else {
            return;
        };
        let mut asked = progress.asked.subscribe();
        let settling = async {
            let _ = asked.wait_for(|asked| *asked).await;
            loop {
                let open = self.network.group_links();
                if progress.answered.lock().unwrap().is_subset(&open) {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        };
        let _ = tokio::time::timeout_at((progress.since + SETTLE_LIMIT).into(), settling).await;
    }

    /// Makes this machine reachable for its group as the daemon starts.
    pub(crate) async fn start_saved(&self) -> Result<bool, ErrorBody> {
        let mut node = self.node.lock().await;
        Ok(self.started(&mut node).await?.is_some())
    }
}

/// For how long an invitation stands without the command that opened it asking again.
const INVITATION_HOLD: Duration = Duration::from_secs(20);

/// How often the member looks for members it has no session with.
const RETRY: Duration = Duration::from_secs(60);
/// How soon it looks again after a session it opened has ended.
const RETRY_SOON: Duration = Duration::from_secs(2);
/// For how long after the member started a command waits for its first sessions.
const SETTLE_LIMIT: Duration = Duration::from_secs(3);

/// What the first round of calls to the other members came to.
struct Progress {
    since: Instant,
    /// Every member was called once and answered or failed to.
    asked: watch::Sender<bool>,
    /// The machines of the members that answered.
    answered: std::sync::Mutex<BTreeSet<String>>,
}

/// The task that keeps one session with every member that runs. The sessions end with it.
struct Keeper {
    task: tokio::task::JoinHandle<()>,
    progress: Arc<Progress>,
}

impl Keeper {
    fn start(node: Arc<Node>, network: Network) -> Self {
        let progress = Arc::new(Progress {
            since: Instant::now(),
            asked: watch::channel(false).0,
            answered: std::sync::Mutex::default(),
        });
        let keeping = Keeping {
            node,
            network,
            progress: progress.clone(),
            opened: HashMap::new(),
            arrived: HashMap::new(),
            sessions: JoinSet::new(),
            calling: HashSet::new(),
            calls: JoinSet::new(),
            first_round: true,
            silent: HashSet::new(),
        };
        Self {
            task: tokio::spawn(keeping.run()),
            progress,
        }
    }
}

impl Drop for Keeper {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// GROUP-79: every member opens one session to every other member that runs, so a pair that
/// both run has two, and either one carries what they say to each other. A member that starts
/// again therefore reaches the others by itself, also where the others still hold the sessions
/// of the process that is gone. An arriving session takes the place of the earlier one that
/// member opened.
struct Keeping {
    node: Arc<Node>,
    network: Network,
    progress: Arc<Progress>,
    /// The session this machine opened to each member, and the one each member opened here.
    opened: HashMap<PublicKey, AbortHandle>,
    arrived: HashMap<PublicKey, AbortHandle>,
    sessions: JoinSet<()>,
    calling: HashSet<PublicKey>,
    calls: JoinSet<(Member, Result<Session, String>)>,
    first_round: bool,
    /// The members whose silence the log already tells of.
    silent: HashSet<PublicKey>,
}

impl Keeping {
    async fn run(mut self) {
        let Some(mut incoming) = self.node.sessions() else {
            return;
        };
        let mut events = self.node.events();
        let mut retry = tokio::time::interval(RETRY);
        // A look at the members sooner than the next regular one, after something changed.
        let mut soon: Option<tokio::time::Instant> = None;
        loop {
            tokio::select! {
                _ = retry.tick() => self.call_missing(),
                () = async { tokio::time::sleep_until(soon.expect("checked")).await }, if soon.is_some() => {
                    soon = None;
                    self.call_missing();
                }
                Some(session) = incoming.recv() => self.serve(session, false),
                Some(called) = self.calls.join_next(), if !self.calls.is_empty() => {
                    if let Ok((member, outcome)) = called {
                        self.calling.remove(&member.key);
                        match outcome {
                            Ok(session) => {
                                self.silent.remove(&member.key);
                                if self.first_round {
                                    self.progress.answered.lock().unwrap().insert(member.machine_id);
                                }
                                self.serve(session, true);
                            }
                            Err(why) => {
                                if self.silent.insert(member.key) {
                                    crate::log(
                                        "info",
                                        &format!("group member {} does not answer: {why}", member.name),
                                    );
                                }
                            }
                        }
                    }
                    if self.calls.is_empty() {
                        self.first_round = false;
                        self.progress.asked.send_replace(true);
                    }
                }
                Some(ended) = self.sessions.join_next_with_id(), if !self.sessions.is_empty() => {
                    let id = match ended {
                        Ok((id, ())) => id,
                        Err(error) => error.id(),
                    };
                    self.arrived.retain(|_, session| session.id() != id);
                    let before = self.opened.len();
                    self.opened.retain(|_, session| session.id() != id);
                    if self.opened.len() != before {
                        soon = Some(tokio::time::Instant::now() + RETRY_SOON);
                    }
                }
                event = events.recv() => match event {
                    Ok(Event::Joined(_) | Event::RosterChanged)
                    | Err(broadcast::error::RecvError::Lagged(_)) => {
                        self.drop_departed();
                        self.call_missing();
                    }
                    Err(broadcast::error::RecvError::Closed) => return,
                },
            }
        }
    }

    fn drop_departed(&mut self) {
        let members: HashSet<PublicKey> = self.node.members().iter().map(|m| m.key).collect();
        for sessions in [&mut self.opened, &mut self.arrived] {
            sessions.retain(|key, session| {
                let stays = members.contains(key);
                if !stays {
                    session.abort();
                }
                stays
            });
        }
    }

    fn call_missing(&mut self) {
        let own = self.node.key();
        for member in self.node.members() {
            if member.key != own
                && !self.opened.contains_key(&member.key)
                && !self.calling.contains(&member.key)
            {
                self.call(member);
            }
        }
        if self.calls.is_empty() {
            self.first_round = false;
            self.progress.asked.send_replace(true);
        }
    }

    /// Compares rosters with `member`, so that each knows the other as a member, and opens a
    /// session to it.
    fn call(&mut self, member: Member) {
        self.calling.insert(member.key);
        let node = self.node.clone();
        self.calls.spawn(async move {
            let outcome = async {
                node.compare_with(member.key).await?;
                node.open_session(member.key).await
            };
            let outcome: anyhow::Result<_> = outcome.await;
            (member, outcome.map_err(|error| format!("{error:#}")))
        });
    }

    fn serve(&mut self, session: Session, opened: bool) {
        let key = session.member.key;
        let network = self.network.clone();
        let abort = self.sessions.spawn(async move {
            let Session {
                member,
                read,
                write,
                line,
            } = session;
            let name = member.name.clone();
            let peer = GroupMember {
                machine_id: member.machine_id,
                key: member.key.to_string(),
            };
            let result = network
                .group_session(peer, opened, BufReader::new(read), write)
                .await;
            drop(line);
            if let Err(error) = result {
                crate::log(
                    "info",
                    &format!(
                        "the session with group member {name} ended: {}",
                        error.message
                    ),
                );
            }
        });
        let sessions = if opened {
            &mut self.opened
        } else {
            &mut self.arrived
        };
        if let Some(earlier) = sessions.insert(key, abort) {
            earlier.abort();
        }
    }
}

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
            let found = found.await.map_err(failed)?;
            self.group.run(&mut node, found);
        }
        let member = node.as_deref().expect("started or founded");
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
        if let Some(node) = self.group.node.lock().await.as_deref() {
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
        let joined = joined.await.map_err(failed)?;
        self.group.run(&mut node, joined);
        Ok(wire::GroupJoinResult {
            members: members(node.as_deref()),
        })
    }

    async fn group_leave(&self) -> Result<wire::GroupLeaveResult, ErrorBody> {
        let mut node = self.group.node.lock().await;
        if self.group.started(&mut node).await?.is_none() {
            return Err(api::error("refused", "This machine is in no group."));
        }
        let member = node.take().expect("started");
        self.group.stop();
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
