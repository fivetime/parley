//! A member's presence on the network: it answers machines that join with a code and members
//! that compare rosters, calls other members for the same, and opens the lasting sessions over
//! which the members' daemons talk.
//!
//! Every connection is between two public keys that the transport has proven to each other
//! before a byte of these exchanges is read (the library's TLS with raw public keys), so
//! `remote_id` below is the caller, not a claim.

use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use anyhow::{Context, Result, anyhow, bail};
use iroh::{
    Endpoint, EndpointAddr, PublicKey, RelayConfig, RelayMap, RelayMode, RelayUrl, SecretKey,
    TransportAddr,
    endpoint::{Connection, RecvStream, SendStream, presets},
    tls::CaTlsConfig,
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use tokio::sync::{broadcast, mpsc};

use crate::{
    code::{JoinCode, Token},
    roster::{Admission, Departure, Member, Roster},
    state::Membership,
};

const JOIN: &[u8] = b"facade/group/join/1";
const SYNC: &[u8] = b"facade/group/sync/1";
const SESSION: &[u8] = b"facade/group/session/1";

/// How long a machine waits for its relay before it says the network is not there.
const ONLINE_TIMEOUT: Duration = Duration::from_secs(15);
/// How long one call to another member may take from dialing to its answer.
const CALL_TIMEOUT: Duration = Duration::from_secs(if cfg!(test) { 4 } else { 15 });
/// The longest an invitation stands.
pub const INVITATION_LIMIT: Duration = Duration::from_secs(600);
/// A roster of the most members allowed stays well below this.
const MESSAGE_LIMIT: usize = 1 << 20;

/// Where the members of a group meet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Relays {
    /// The public relays and lookup service of the transport library's makers.
    Public,
    /// One relay somebody runs for the group; nothing else is contacted.
    At(RelayUrl),
}

/// What the node tells those who watch it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// A machine joined with this node's invitation.
    Joined(Member),
    /// The roster changed in a comparison with another member.
    RosterChanged,
}

/// A lasting two-way stream with one member, whose key the transport proved.
pub struct Session {
    pub member: Member,
    pub read: RecvStream,
    pub write: SendStream,
    pub line: Line,
}

/// The connection under a session. The session ends for both sides when this is dropped.
pub struct Line(Connection);

impl Line {
    /// Resolves when the connection has ended, whichever side ended it.
    pub async fn closed(&self) {
        self.0.closed().await;
    }
}

impl Drop for Line {
    fn drop(&mut self) {
        self.0.close(0u32.into(), b"closed");
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct JoinRequest {
    token: Vec<u8>,
    machine_id: String,
    name: String,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Reply {
    Roster(Roster),
    Refused(Refusal),
}

/// Why a member turned a caller away.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Refusal {
    /// No invitation stands, or the code is not the one of the invitation that does.
    NoInvitation,
    /// The caller's name or machine ID cannot stand in a roster, or the group is full.
    NotAdmitted,
    /// The caller is no member of the answering machine's group.
    NotAMember,
    /// The request could not be read.
    Unreadable,
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::NoInvitation => {
                "The join code is no longer valid. Ask for a new one with 'parley invite'."
            }
            Self::NotAdmitted => "The group could not take this machine in.",
            Self::NotAMember => "The other machine does not count this machine as a member.",
            Self::Unreadable => "The other machine could not read the request.",
        })
    }
}

impl std::error::Error for Refusal {}

struct Invitation {
    token: Token,
    until: Instant,
}

struct Shared {
    folder: PathBuf,
    membership: Mutex<Membership>,
    invitation: Mutex<Option<Invitation>>,
    events: broadcast::Sender<Event>,
    sessions: mpsc::UnboundedSender<Session>,
}

/// A member, reachable for as long as this value lives.
pub struct Node {
    endpoint: Endpoint,
    shared: Arc<Shared>,
    accepting: tokio::task::JoinHandle<()>,
    sessions: Mutex<Option<mpsc::UnboundedReceiver<Session>>>,
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs())
}

async fn bind(secret: SecretKey, relays: &Relays) -> Result<Endpoint> {
    let builder = match relays {
        Relays::Public => Endpoint::builder(presets::N0),
        Relays::At(url) => {
            // A relay reached over plain HTTP has no QUIC side to ask for this machine's
            // public address.
            let mode = if url.scheme() == "http" {
                RelayMode::Custom(RelayMap::from_iter([RelayConfig::new(url.clone(), None)]))
            } else {
                RelayMode::custom([url.clone()])
            };
            // GROUP-45: whoever runs a relay of their own may have signed its certificate
            // themselves, so it is checked as this computer checks any other.
            Endpoint::builder(presets::Minimal)
                .relay_mode(mode)
                .ca_tls_config(CaTlsConfig::system())
        }
    };
    builder
        .secret_key(secret)
        .alpns(vec![JOIN.to_vec(), SYNC.to_vec(), SESSION.to_vec()])
        .bind()
        .await
        .map_err(|error| anyhow!("Could not open the network: {error:#}"))
}

/// Waits until the endpoint is connected to its relay and returns that relay.
async fn home_relay(endpoint: &Endpoint) -> Result<RelayUrl> {
    if tokio::time::timeout(ONLINE_TIMEOUT, endpoint.online())
        .await
        .is_err()
    {
        bail!("Could not reach the relay. Check this machine's internet connection.");
    }
    endpoint
        .addr()
        .relay_urls()
        .next()
        .cloned()
        .context("The relay gave this machine no address.")
}

fn relays_of(relay: &Option<RelayUrl>) -> Relays {
    relay.clone().map_or(Relays::Public, Relays::At)
}

async fn send<T: Serialize>(stream: &mut iroh::endpoint::SendStream, message: &T) -> Result<()> {
    stream.write_all(&serde_json::to_vec(message)?).await?;
    stream.finish()?;
    Ok(())
}

async fn receive<T: DeserializeOwned>(stream: &mut iroh::endpoint::RecvStream) -> Result<T> {
    Ok(serde_json::from_slice(
        &stream.read_to_end(MESSAGE_LIMIT).await?,
    )?)
}

impl Shared {
    fn roster(&self) -> Roster {
        self.membership
            .lock()
            .expect("membership lock")
            .roster
            .clone()
    }

    /// Changes the roster and saves it before anybody is told.
    fn change<T>(&self, change: impl FnOnce(&mut Roster) -> Result<T>) -> Result<T> {
        let mut membership = self.membership.lock().expect("membership lock");
        let before = membership.roster.clone();
        let result = change(&mut membership.roster)?;
        if membership.roster != before
            && let Err(error) = membership.save(&self.folder)
        {
            membership.roster = before;
            return Err(error).context("Could not save the group");
        }
        Ok(result)
    }

    /// A machine shows a join code.
    fn admit(&self, caller: PublicKey, request: &[u8]) -> Reply {
        let Ok(request) = serde_json::from_slice::<JoinRequest>(request) else {
            return Reply::Refused(Refusal::Unreadable);
        };
        let invited = self
            .invitation
            .lock()
            .expect("invitation lock")
            .as_ref()
            .is_some_and(|open| Instant::now() < open.until && open.token.matches(&request.token));
        if !invited {
            return Reply::Refused(Refusal::NoInvitation);
        }
        let secret = self
            .membership
            .lock()
            .expect("membership lock")
            .secret
            .clone();
        let admitted = self.change(|roster| {
            let admission = Admission::issue(
                &secret,
                roster.group(),
                caller,
                &request.machine_id,
                &request.name,
                now(),
            )?;
            roster.admit(admission)?;
            Ok(roster.clone())
        });
        match admitted {
            Ok(roster) => {
                if let Some(member) = roster.member(&caller) {
                    let _ = self.events.send(Event::Joined(member));
                }
                Reply::Roster(roster)
            }
            Err(_) => Reply::Refused(Refusal::NotAdmitted),
        }
    }

    /// A caller compares rosters. What it sends is taken in first: every part is signed, so it
    /// is true whoever carries it, and it may be the very admission that makes the caller a
    /// member. The roster goes back only to a member.
    fn compare(&self, caller: PublicKey, theirs: &[u8]) -> Reply {
        let Ok(theirs) = serde_json::from_slice::<Roster>(theirs) else {
            return Reply::Refused(Refusal::Unreadable);
        };
        let merged = self.change(|roster| Ok((roster.merge(&theirs)?, roster.clone())));
        match merged {
            Ok((changed, roster)) if roster.member(&caller).is_some() => {
                if changed {
                    let _ = self.events.send(Event::RosterChanged);
                }
                Reply::Roster(roster)
            }
            _ => Reply::Refused(Refusal::NotAMember),
        }
    }

    async fn answer(self: Arc<Self>, connection: Connection) -> Result<()> {
        let caller = connection.remote_id();
        if connection.alpn() == SESSION {
            return self.accept_session(caller, connection).await;
        }
        let (mut sending, mut receiving) = connection.accept_bi().await?;
        let request = receiving.read_to_end(MESSAGE_LIMIT).await?;
        let reply = match connection.alpn() {
            alpn if alpn == JOIN => self.admit(caller, &request),
            _ => self.compare(caller, &request),
        };
        send(&mut sending, &reply).await?;
        // The caller closes once it has read the answer.
        let _ = tokio::time::timeout(CALL_TIMEOUT, connection.closed()).await;
        Ok(())
    }
}

impl Shared {
    /// A member opens a session. Anybody else is turned away before a byte is read.
    async fn accept_session(&self, caller: PublicKey, connection: Connection) -> Result<()> {
        let Some(member) = self.roster().member(&caller) else {
            connection.close(1u32.into(), b"not a member");
            return Ok(());
        };
        let line = Line(connection);
        let (write, read) = tokio::time::timeout(CALL_TIMEOUT, line.0.accept_bi())
            .await
            .context("The member opened no session.")??;
        let _ = self.sessions.send(Session {
            member,
            read,
            write,
            line,
        });
        Ok(())
    }
}

/// One request to `callee`, one answer.
async fn call<T: Serialize>(
    endpoint: &Endpoint,
    callee: EndpointAddr,
    alpn: &[u8],
    request: &T,
) -> Result<Roster> {
    let exchange = async {
        let connection = endpoint
            .connect(callee, alpn)
            .await
            .map_err(|error| anyhow!("Could not reach the other machine: {error:#}"))?;
        let (mut sending, mut receiving) = connection.open_bi().await?;
        send(&mut sending, request).await?;
        let reply: Reply = receive(&mut receiving).await?;
        connection.close(0u32.into(), b"done");
        match reply {
            Reply::Roster(roster) => Ok(roster),
            Reply::Refused(refusal) => Err(refusal.into()),
        }
    };
    tokio::time::timeout(CALL_TIMEOUT, exchange)
        .await
        .unwrap_or_else(|_| bail!("The other machine did not answer in time."))
}

impl Node {
    /// Makes a group of one, this machine, and starts answering for it.
    pub async fn found(
        folder: &Path,
        machine_id: &str,
        name: &str,
        relays: &Relays,
    ) -> Result<Self> {
        let secret = SecretKey::generate();
        let membership = Membership {
            roster: Roster::found(&secret, machine_id, name, now())?,
            relay: match relays {
                Relays::Public => None,
                Relays::At(url) => Some(url.clone()),
            },
            secret,
        };
        membership
            .save(folder)
            .context("Could not save the group")?;
        Self::start(folder, membership).await
    }

    /// Starts answering for the group this machine already belongs to.
    pub async fn start(folder: &Path, membership: Membership) -> Result<Self> {
        let endpoint = bind(membership.secret.clone(), &relays_of(&membership.relay)).await?;
        Ok(Self::serve(folder, membership, endpoint))
    }

    fn serve(folder: &Path, membership: Membership, endpoint: Endpoint) -> Self {
        let (sessions, incoming_sessions) = mpsc::unbounded_channel();
        let shared = Arc::new(Shared {
            folder: folder.to_owned(),
            membership: Mutex::new(membership),
            invitation: Mutex::new(None),
            events: broadcast::channel(64).0,
            sessions,
        });
        let accepting = tokio::spawn({
            let (endpoint, shared) = (endpoint.clone(), shared.clone());
            async move {
                while let Some(incoming) = endpoint.accept().await {
                    let shared = shared.clone();
                    tokio::spawn(async move {
                        if let Ok(connection) = incoming.await {
                            let _ = shared.answer(connection).await;
                        }
                    });
                }
            }
        });
        Self {
            endpoint,
            shared,
            accepting,
            sessions: Mutex::new(Some(incoming_sessions)),
        }
    }

    /// Joins the group of the member that gave out `code`, under a key made for this group,
    /// and starts answering for it. The group's relay is the code's unless that is one of the
    /// public ones.
    pub async fn join(
        folder: &Path,
        code: &JoinCode,
        machine_id: &str,
        name: &str,
    ) -> Result<Self> {
        let public = iroh::defaults::prod::default_relay_map().contains(&code.relay);
        let relay = (!public).then(|| code.relay.clone());
        let secret = SecretKey::generate();
        let endpoint = bind(secret.clone(), &relays_of(&relay)).await?;
        let inviter =
            EndpointAddr::from_parts(code.inviter, [TransportAddr::Relay(code.relay.clone())]);
        let request = JoinRequest {
            token: code.token.as_bytes().to_vec(),
            machine_id: machine_id.to_owned(),
            name: name.to_owned(),
        };
        let joined = async {
            let roster = call(&endpoint, inviter, JOIN, &request).await?;
            roster
                .verify()
                .context("The group's roster does not hold")?;
            if roster.member(&code.inviter).is_none() || roster.member(&secret.public()).is_none() {
                bail!("The other machine answered with a roster this machine is not in.");
            }
            let membership = Membership {
                secret,
                relay,
                roster,
            };
            membership
                .save(folder)
                .context("Could not save the group")?;
            Ok(membership)
        }
        .await;
        match joined {
            Ok(membership) => Ok(Self::serve(folder, membership, endpoint)),
            Err(error) => {
                endpoint.close().await;
                Err(error)
            }
        }
    }

    /// Opens an invitation for `lasting`, at most [`INVITATION_LIMIT`], in place of any earlier
    /// one, and returns its code.
    pub async fn invite(&self, lasting: Duration) -> Result<JoinCode> {
        let relay = home_relay(&self.endpoint).await?;
        let token = Token::generate();
        *self.shared.invitation.lock().expect("invitation lock") = Some(Invitation {
            token,
            until: Instant::now() + lasting.min(INVITATION_LIMIT),
        });
        Ok(JoinCode {
            inviter: self.endpoint.id(),
            token,
            relay,
        })
    }

    /// Lets the standing invitation stand for `lasting` from now, whatever time it had left.
    /// Returns whether one stands: an invitation that ran out stays ended.
    pub fn hold_invitation(&self, lasting: Duration) -> bool {
        let mut invitation = self.shared.invitation.lock().expect("invitation lock");
        match invitation.as_mut() {
            Some(open) if Instant::now() < open.until => {
                open.until = Instant::now() + lasting.min(INVITATION_LIMIT);
                true
            }
            _ => {
                *invitation = None;
                false
            }
        }
    }

    /// For how long the invitation still stands; `None` where none does.
    pub fn invitation_left(&self) -> Option<Duration> {
        let invitation = self.shared.invitation.lock().expect("invitation lock");
        let left = invitation
            .as_ref()?
            .until
            .checked_duration_since(Instant::now())?;
        (!left.is_zero()).then_some(left)
    }

    /// Ends the invitation: its code lets nobody else in.
    pub fn end_invitation(&self) {
        *self.shared.invitation.lock().expect("invitation lock") = None;
    }

    /// This machine's key in the group.
    pub fn key(&self) -> PublicKey {
        self.endpoint.id()
    }

    pub fn roster(&self) -> Roster {
        self.shared.roster()
    }

    /// The members as this machine knows them now.
    pub fn members(&self) -> Vec<Member> {
        self.roster().members()
    }

    pub fn events(&self) -> broadcast::Receiver<Event> {
        self.shared.events.subscribe()
    }

    fn address(&self, member: PublicKey) -> EndpointAddr {
        match &self
            .shared
            .membership
            .lock()
            .expect("membership lock")
            .relay
        {
            Some(relay) => EndpointAddr::from_parts(member, [TransportAddr::Relay(relay.clone())]),
            None => EndpointAddr::new(member),
        }
    }

    /// The sessions other members open with this one. There is one receiver; a second call
    /// returns nothing.
    pub fn sessions(&self) -> Option<mpsc::UnboundedReceiver<Session>> {
        self.sessions.lock().expect("sessions lock").take()
    }

    /// Opens a session with `member`. The other side sees it once something is written.
    pub async fn open_session(&self, member: PublicKey) -> Result<Session> {
        let Some(found) = self.roster().member(&member) else {
            bail!("That machine is not in the group.");
        };
        let opening = async {
            let connection = self
                .endpoint
                .connect(self.address(member), SESSION)
                .await
                .map_err(|error| anyhow!("Could not reach the other machine: {error:#}"))?;
            let line = Line(connection);
            let (write, read) = line.0.open_bi().await?;
            Ok(Session {
                member: found,
                read,
                write,
                line,
            })
        };
        tokio::time::timeout(CALL_TIMEOUT, opening)
            .await
            .unwrap_or_else(|_| bail!("The other machine did not answer in time."))
    }

    /// Compares rosters with `member`, each side taking in what the other knows. Returns
    /// whether this machine learned something.
    pub async fn compare_with(&self, member: PublicKey) -> Result<bool> {
        let theirs = call(&self.endpoint, self.address(member), SYNC, &self.roster()).await?;
        let changed = self.shared.change(|roster| Ok(roster.merge(&theirs)?))?;
        if changed {
            let _ = self.shared.events.send(Event::RosterChanged);
        }
        Ok(changed)
    }

    /// Leaves the group: tells the members that answer within the call's time, forgets the key
    /// and the roster, and stops answering. Returns how many members were told.
    pub async fn leave(&self) -> Result<usize> {
        let secret = self
            .shared
            .membership
            .lock()
            .expect("membership lock")
            .secret
            .clone();
        let departure = Departure::sign(&secret, self.roster().group(), now());
        let others: Vec<PublicKey> = self
            .members()
            .into_iter()
            .map(|m| m.key)
            .filter(|key| *key != self.key())
            .collect();
        self.shared
            .change(|roster| Ok(roster.record_departure(departure)?))?;
        let roster = self.roster();
        let mut telling = tokio::task::JoinSet::new();
        for member in others {
            let (endpoint, callee, roster) =
                (self.endpoint.clone(), self.address(member), roster.clone());
            telling.spawn(async move { call(&endpoint, callee, SYNC, &roster).await });
        }
        let mut told = 0;
        while let Some(result) = telling.join_next().await {
            // A member that has taken in the departure answers that the caller is no member.
            let refused = |error: &anyhow::Error| {
                error.downcast_ref::<Refusal>() == Some(&Refusal::NotAMember)
            };
            if matches!(&result, Ok(Err(error)) if refused(error)) {
                told += 1;
            }
        }
        Membership::remove(&self.shared.folder).context("Could not remove the saved group")?;
        self.close().await;
        Ok(told)
    }

    /// Stops answering; the membership stays saved.
    pub async fn close(&self) {
        self.accepting.abort();
        self.endpoint.close().await;
    }
}

#[cfg(test)]
mod tests {
    use std::net::Ipv4Addr;

    use iroh_relay::server::{RelayConfig as RelayServerConfig, Server, ServerConfig};

    use super::*;
    use crate::testing::Folder;

    /// A relay on this machine, reached over plain HTTP.
    async fn relay() -> (Server, Relays) {
        let mut config = ServerConfig::default();
        config.relay = Some(RelayServerConfig::new((Ipv4Addr::LOCALHOST, 0)));
        let server = Server::spawn(config).await.expect("start the test relay");
        let url = format!("http://{}", server.http_addr().expect("relay address"));
        (server, Relays::At(url.parse().expect("relay url")))
    }

    fn id(n: u8) -> String {
        format!("00000000-0000-4000-8000-0000000000{n:02x}")
    }

    /// The members' names in the order of the alphabet: machines that join within one second
    /// are listed in the order of their keys, which no test can foresee.
    fn names(node: &Node) -> Vec<String> {
        let mut names: Vec<String> = node
            .members()
            .into_iter()
            .map(|member| member.name)
            .collect();
        names.sort();
        names
    }

    const LONG: Duration = Duration::from_secs(600);

    /// GROUP-30, GROUP-31: a machine with the code joins, both sides then name the same
    /// members, the inviter is told who came, and both have saved the group.
    #[tokio::test]
    async fn a_machine_with_the_code_joins() {
        let (_relay, relays) = relay().await;
        let (fa, fb) = (Folder::new(), Folder::new());
        let a = Node::found(fa.path(), &id(1), "a", &relays).await.unwrap();
        let mut events = a.events();
        let code = a.invite(LONG).await.unwrap();
        let text = code.to_string();

        let b = Node::join(fb.path(), &text.parse().unwrap(), &id(2), "b")
            .await
            .unwrap();
        assert_eq!(names(&a), ["a", "b"]);
        assert_eq!(a.roster(), b.roster());
        let Event::Joined(member) = events.recv().await.unwrap() else {
            panic!("no join event")
        };
        assert_eq!(
            (member.name.as_str(), member.key, member.issuer),
            ("b", b.key(), a.key())
        );

        for (folder, node) in [(&fa, &a), (&fb, &b)] {
            let saved = Membership::load(folder.path()).unwrap().unwrap();
            assert_eq!(
                (saved.roster, saved.secret.public()),
                (node.roster(), node.key())
            );
            assert_eq!(relays_of(&saved.relay), relays);
        }
    }

    /// GROUP-32: without an invitation, after it ended, after its time, and with another
    /// invitation's code, nobody is let in and nothing is saved on the caller's side.
    #[tokio::test]
    async fn a_code_works_only_while_its_invitation_stands() {
        let (_relay, relays) = relay().await;
        let (fa, fb) = (Folder::new(), Folder::new());
        let a = Node::found(fa.path(), &id(1), "a", &relays).await.unwrap();
        let refused = async |code: &JoinCode| {
            let error = Node::join(fb.path(), code, &id(2), "b")
                .await
                .err()
                .expect("refused");
            assert_eq!(
                error.downcast_ref::<Refusal>(),
                Some(&Refusal::NoInvitation),
                "{error:#}"
            );
            assert!(Membership::load(fb.path()).unwrap().is_none());
        };

        let first = a.invite(LONG).await.unwrap();
        a.end_invitation();
        refused(&first).await;

        let second = a.invite(LONG).await.unwrap();
        refused(&first).await;
        let expired = a.invite(Duration::ZERO).await.unwrap();
        refused(&second).await;
        refused(&expired).await;
        assert_eq!(names(&a), ["a"]);
    }

    /// GROUP-42: an invitation that is held stands on, one that ran out cannot be held, and
    /// the time left is told.
    #[tokio::test]
    async fn an_invitation_stands_while_it_is_held() {
        let (_relay, relays) = relay().await;
        let (fa, fb) = (Folder::new(), Folder::new());
        let a = Node::found(fa.path(), &id(1), "a", &relays).await.unwrap();
        assert_eq!(a.invitation_left(), None);
        assert!(!a.hold_invitation(LONG));

        let code = a.invite(Duration::from_millis(1)).await.unwrap();
        tokio::time::sleep(Duration::from_millis(20)).await;
        assert!(!a.hold_invitation(LONG), "it ran out before it was held");
        assert_eq!(a.invitation_left(), None);

        let code2 = a.invite(Duration::from_secs(5)).await.unwrap();
        assert!(a.hold_invitation(LONG));
        assert!(a.invitation_left().unwrap() > Duration::from_secs(500));
        assert!(Node::join(fb.path(), &code, &id(2), "b").await.is_err());
        Node::join(fb.path(), &code2, &id(2), "b").await.unwrap();
    }

    /// GROUP-33: one invitation lets in several machines while it stands.
    #[tokio::test]
    async fn one_invitation_admits_several_machines() {
        let (_relay, relays) = relay().await;
        let (fa, fb, fc) = (Folder::new(), Folder::new(), Folder::new());
        let a = Node::found(fa.path(), &id(1), "a", &relays).await.unwrap();
        let code = a.invite(LONG).await.unwrap();
        let (ib, ic) = (id(2), id(3));
        let (b, c) = tokio::join!(
            Node::join(fb.path(), &code, &ib, "b"),
            Node::join(fc.path(), &code, &ic, "c"),
        );
        let (_b, _c) = (b.unwrap(), c.unwrap());
        assert_eq!(names(&a).len(), 3);
    }

    /// GROUP-34: a name or machine ID that cannot stand in a roster is refused by the inviter.
    #[tokio::test]
    async fn a_machine_with_a_bad_name_is_not_admitted() {
        let (_relay, relays) = relay().await;
        let (fa, fb) = (Folder::new(), Folder::new());
        let a = Node::found(fa.path(), &id(1), "a", &relays).await.unwrap();
        let code = a.invite(LONG).await.unwrap();
        for (machine, name) in [
            (id(2), "two\nlines".to_owned()),
            ("nope".to_owned(), "b".to_owned()),
        ] {
            let error = Node::join(fb.path(), &code, &machine, &name)
                .await
                .err()
                .expect("refused");
            assert_eq!(
                error.downcast_ref::<Refusal>(),
                Some(&Refusal::NotAdmitted),
                "{error:#}"
            );
        }
        assert_eq!(names(&a), ["a"]);
    }

    /// GROUP-35, GROUP-36: members that never met learn of each other by comparing rosters:
    /// c joined through b, a hears of c from c itself, whose admission b signed.
    #[tokio::test]
    async fn members_that_never_met_compare_rosters() {
        let (_relay, relays) = relay().await;
        let (fa, fb, fc) = (Folder::new(), Folder::new(), Folder::new());
        let a = Node::found(fa.path(), &id(1), "a", &relays).await.unwrap();
        let b = Node::join(fb.path(), &a.invite(LONG).await.unwrap(), &id(2), "b")
            .await
            .unwrap();
        let c = Node::join(fc.path(), &b.invite(LONG).await.unwrap(), &id(3), "c")
            .await
            .unwrap();
        assert_eq!(names(&a), ["a", "b"]);

        let mut events = a.events();
        assert!(
            !c.compare_with(a.key()).await.unwrap(),
            "c knew everything already"
        );
        assert_eq!(names(&a), ["a", "b", "c"]);
        assert_eq!(events.recv().await.unwrap(), Event::RosterChanged);
        assert_eq!(
            Membership::load(fa.path()).unwrap().unwrap().roster,
            c.roster()
        );
        assert!(!a.compare_with(c.key()).await.unwrap());
    }

    /// GROUP-37: a machine that is no member learns nothing: its roster of another group is
    /// refused, and so is a caller that shows the group's own roster without being in it.
    #[tokio::test]
    async fn a_stranger_gets_no_roster() {
        let (_relay, relays) = relay().await;
        let (fa, fx) = (Folder::new(), Folder::new());
        let a = Node::found(fa.path(), &id(1), "a", &relays).await.unwrap();
        let x = Node::found(fx.path(), &id(9), "x", &relays).await.unwrap();
        let other_group = x.compare_with(a.key()).await.unwrap_err();
        assert_eq!(
            other_group.downcast_ref::<Refusal>(),
            Some(&Refusal::NotAMember)
        );

        let copied = call(&x.endpoint, x.address(a.key()), SYNC, &a.roster())
            .await
            .unwrap_err();
        assert_eq!(copied.downcast_ref::<Refusal>(), Some(&Refusal::NotAMember));
        assert_eq!(
            (names(&a), names(&x)),
            (vec!["a".to_owned()], vec!["x".to_owned()])
        );
    }

    /// GROUP-38, GROUP-39: a member that leaves tells those that answer, keeps nothing, and is
    /// no member to them; one that was away hears it at its next comparison, and the one that
    /// left cannot compare any more.
    #[tokio::test]
    async fn a_member_that_leaves_is_gone_for_all() {
        let (_relay, relays) = relay().await;
        let (fa, fb, fc) = (Folder::new(), Folder::new(), Folder::new());
        let a = Node::found(fa.path(), &id(1), "a", &relays).await.unwrap();
        let code = a.invite(LONG).await.unwrap();
        let b = Node::join(fb.path(), &code, &id(2), "b").await.unwrap();
        let c = Node::join(fc.path(), &code, &id(3), "c").await.unwrap();
        b.compare_with(a.key()).await.unwrap();
        let away = Membership::load(fc.path()).unwrap().unwrap();
        c.close().await;

        assert_eq!(b.leave().await.unwrap(), 1, "a answered, c was away");
        assert!(Membership::load(fb.path()).unwrap().is_none());
        assert_eq!(names(&a), ["a", "c"]);

        let c = Node::start(fc.path(), away).await.unwrap();
        assert_eq!(names(&c), ["a", "b", "c"]);
        assert!(c.compare_with(a.key()).await.unwrap());
        assert_eq!(names(&c), ["a", "c"]);
    }

    /// GROUP-40: a member that starts again from its saved file is the same member.
    #[tokio::test]
    async fn a_restarted_member_is_the_same_member() {
        let (_relay, relays) = relay().await;
        let (fa, fb) = (Folder::new(), Folder::new());
        let a = Node::found(fa.path(), &id(1), "a", &relays).await.unwrap();
        let b = Node::join(fb.path(), &a.invite(LONG).await.unwrap(), &id(2), "b")
            .await
            .unwrap();
        let key = b.key();
        b.close().await;
        let b = Node::start(fb.path(), Membership::load(fb.path()).unwrap().unwrap())
            .await
            .unwrap();
        assert_eq!(b.key(), key);
        assert!(!b.compare_with(a.key()).await.unwrap());
        assert!(!a.compare_with(b.key()).await.unwrap());
    }

    /// GROUP-41: calling a member that is not running fails within the call's time and says
    /// so; nothing is changed.
    #[tokio::test]
    async fn a_member_that_is_not_running_cannot_be_reached() {
        let (_relay, relays) = relay().await;
        let (fa, fb) = (Folder::new(), Folder::new());
        let a = Node::found(fa.path(), &id(1), "a", &relays).await.unwrap();
        let b = Node::join(fb.path(), &a.invite(LONG).await.unwrap(), &id(2), "b")
            .await
            .unwrap();
        let key = b.key();
        b.close().await;
        let started = Instant::now();
        let error = a.compare_with(key).await.unwrap_err().to_string();
        assert!(
            error.contains("reach") || error.contains("answer"),
            "{error}"
        );
        assert!(started.elapsed() < CALL_TIMEOUT + Duration::from_secs(2));
        assert_eq!(names(&a), ["a", "b"]);
    }

    /// GROUP-43: a member opens a session with another, each end names the other from the key
    /// the transport proved, bytes pass both ways, and the session ends for both when one end
    /// lets go of it.
    #[tokio::test]
    async fn members_talk_over_a_session() {
        let (_relay, relays) = relay().await;
        let (fa, fb) = (Folder::new(), Folder::new());
        let a = Node::found(fa.path(), &id(1), "a", &relays).await.unwrap();
        let b = Node::join(fb.path(), &a.invite(LONG).await.unwrap(), &id(2), "b")
            .await
            .unwrap();
        let mut incoming = a.sessions().expect("the first receiver");
        assert!(a.sessions().is_none());

        let mut ours = b.open_session(a.key()).await.unwrap();
        assert_eq!(ours.member.name, "a");
        ours.write.write_all(b"ping").await.unwrap();
        let mut theirs = incoming.recv().await.unwrap();
        assert_eq!(
            (theirs.member.name.as_str(), theirs.member.key),
            ("b", b.key())
        );
        let mut bytes = [0; 4];
        theirs.read.read_exact(&mut bytes).await.unwrap();
        assert_eq!(&bytes, b"ping");
        theirs.write.write_all(b"pong").await.unwrap();
        ours.read.read_exact(&mut bytes).await.unwrap();
        assert_eq!(&bytes, b"pong");

        drop(theirs);
        tokio::time::timeout(LONG, ours.line.closed())
            .await
            .unwrap();
        assert!(ours.read.read_exact(&mut bytes).await.is_err());
    }

    /// GROUP-44: a session is for a member the answering machine knows. One it has not heard
    /// of gets none, and gets one after the two compared rosters.
    #[tokio::test]
    async fn only_a_known_member_gets_a_session() {
        let (_relay, relays) = relay().await;
        let (fa, fb, fc) = (Folder::new(), Folder::new(), Folder::new());
        let a = Node::found(fa.path(), &id(1), "a", &relays).await.unwrap();
        let b = Node::join(fb.path(), &a.invite(LONG).await.unwrap(), &id(2), "b")
            .await
            .unwrap();
        let c = Node::join(fc.path(), &b.invite(LONG).await.unwrap(), &id(3), "c")
            .await
            .unwrap();
        let mut incoming = a.sessions().unwrap();

        if let Ok(mut refused) = c.open_session(a.key()).await {
            let _ = refused.write.write_all(b"ping").await;
            tokio::time::timeout(LONG, refused.line.closed())
                .await
                .unwrap();
        }
        assert!(incoming.try_recv().is_err());

        c.compare_with(a.key()).await.unwrap();
        let mut session = c.open_session(a.key()).await.unwrap();
        session.write.write_all(b"ping").await.unwrap();
        assert_eq!(incoming.recv().await.unwrap().member.name, "c");
    }
}
