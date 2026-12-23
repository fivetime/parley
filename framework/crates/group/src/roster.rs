//! Who belongs to a group.
//!
//! A group is named by the public key of the machine that made it. Every member holds an
//! [`Admission`]: a statement signed by the member that let it in, and that member's own
//! admission leads back, one signature at a time, to the founder, who signed its own. A member
//! that leaves signs a [`Departure`]. The roster is the set of both, so two rosters merge by
//! union and every member reaches the same answer whatever the order.

use std::collections::{BTreeMap, BTreeSet};

use iroh::{PublicKey, SecretKey, Signature};
use serde::{Deserialize, Serialize};

/// The most admissions a roster holds; a peer's roster with more is refused.
pub const MEMBER_LIMIT: usize = 256;
/// The longest machine name an admission carries, in bytes.
pub const NAME_LIMIT: usize = 64;

/// One machine let into the group by `issuer`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Admission {
    pub group: PublicKey,
    pub member: PublicKey,
    pub machine_id: String,
    pub name: String,
    /// Seconds since the Unix epoch on the issuer's clock.
    pub issued_at: u64,
    pub issuer: PublicKey,
    pub signature: Signature,
}

/// A member's own statement that it left.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Departure {
    pub group: PublicKey,
    pub member: PublicKey,
    pub left_at: u64,
    pub signature: Signature,
}

/// A member whose admission holds and that has not left.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Member {
    pub key: PublicKey,
    pub machine_id: String,
    pub name: String,
    pub issuer: PublicKey,
    pub issued_at: u64,
}

/// Why a roster or one of its parts was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RosterError {
    OtherGroup,
    BadSignature,
    BadName,
    BadMachineId,
    TooManyMembers,
}

impl std::fmt::Display for RosterError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::OtherGroup => "it belongs to another group",
            Self::BadSignature => "a signature does not match",
            Self::BadName => "a machine name is not valid",
            Self::BadMachineId => "a machine ID is not valid",
            Self::TooManyMembers => "it has too many members",
        })
    }
}

impl std::error::Error for RosterError {}

fn field(out: &mut Vec<u8>, bytes: &[u8]) {
    out.extend_from_slice(&(bytes.len() as u32).to_be_bytes());
    out.extend_from_slice(bytes);
}

fn admission_text(
    group: &PublicKey,
    member: &PublicKey,
    machine_id: &str,
    name: &str,
    issued_at: u64,
    issuer: &PublicKey,
) -> Vec<u8> {
    let mut out = b"facade group admission 1".to_vec();
    field(&mut out, group.as_bytes());
    field(&mut out, member.as_bytes());
    field(&mut out, machine_id.as_bytes());
    field(&mut out, name.as_bytes());
    field(&mut out, &issued_at.to_be_bytes());
    field(&mut out, issuer.as_bytes());
    out
}

fn departure_text(group: &PublicKey, member: &PublicKey, left_at: u64) -> Vec<u8> {
    let mut out = b"facade group departure 1".to_vec();
    field(&mut out, group.as_bytes());
    field(&mut out, member.as_bytes());
    field(&mut out, &left_at.to_be_bytes());
    out
}

/// Whether `name` can stand in an admission: shown in tables, so one line and no control
/// characters.
pub fn valid_name(name: &str) -> bool {
    !name.is_empty() && name.len() <= NAME_LIMIT && !name.chars().any(char::is_control)
}

/// Whether `id` has the form of a machine ID (a UUID in lower case).
pub fn valid_machine_id(id: &str) -> bool {
    id.len() == 36
        && id.bytes().enumerate().all(|(at, byte)| match at {
            8 | 13 | 18 | 23 => byte == b'-',
            _ => byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte),
        })
}

impl Admission {
    /// `issuer` lets `member` into `group`.
    pub fn issue(
        issuer: &SecretKey,
        group: PublicKey,
        member: PublicKey,
        machine_id: &str,
        name: &str,
        issued_at: u64,
    ) -> Result<Self, RosterError> {
        let admission = Self {
            group,
            member,
            machine_id: machine_id.to_owned(),
            name: name.to_owned(),
            issued_at,
            issuer: issuer.public(),
            signature: issuer.sign(&admission_text(
                &group,
                &member,
                machine_id,
                name,
                issued_at,
                &issuer.public(),
            )),
        };
        admission.check()?;
        Ok(admission)
    }

    fn check(&self) -> Result<(), RosterError> {
        if !valid_name(&self.name) {
            return Err(RosterError::BadName);
        }
        if !valid_machine_id(&self.machine_id) {
            return Err(RosterError::BadMachineId);
        }
        let text = admission_text(
            &self.group,
            &self.member,
            &self.machine_id,
            &self.name,
            self.issued_at,
            &self.issuer,
        );
        self.issuer
            .verify(&text, &self.signature)
            .map_err(|_| RosterError::BadSignature)
    }
}

impl Departure {
    pub fn sign(member: &SecretKey, group: PublicKey, left_at: u64) -> Self {
        Self {
            group,
            member: member.public(),
            left_at,
            signature: member.sign(&departure_text(&group, &member.public(), left_at)),
        }
    }

    fn check(&self) -> Result<(), RosterError> {
        self.member
            .verify(
                &departure_text(&self.group, &self.member, self.left_at),
                &self.signature,
            )
            .map_err(|_| RosterError::BadSignature)
    }
}

/// Every admission and departure this machine knows of one group.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Roster {
    group: PublicKey,
    admissions: Vec<Admission>,
    departures: Vec<Departure>,
}

impl Roster {
    /// A new group whose only member is its founder.
    pub fn found(
        founder: &SecretKey,
        machine_id: &str,
        name: &str,
        now: u64,
    ) -> Result<Self, RosterError> {
        let group = founder.public();
        Ok(Self {
            group,
            admissions: vec![Admission::issue(
                founder, group, group, machine_id, name, now,
            )?],
            departures: Vec::new(),
        })
    }

    pub fn group(&self) -> PublicKey {
        self.group
    }

    /// Checks a roster that came from a file or a peer: every part is of this group and
    /// correctly signed.
    pub fn verify(&self) -> Result<(), RosterError> {
        if self.admissions.len() > MEMBER_LIMIT || self.departures.len() > MEMBER_LIMIT {
            return Err(RosterError::TooManyMembers);
        }
        for admission in &self.admissions {
            if admission.group != self.group {
                return Err(RosterError::OtherGroup);
            }
            admission.check()?;
        }
        for departure in &self.departures {
            if departure.group != self.group {
                return Err(RosterError::OtherGroup);
            }
            departure.check()?;
        }
        Ok(())
    }

    /// Takes in what `other` knows. Returns whether this roster changed. Nothing changes when
    /// `other` is refused.
    pub fn merge(&mut self, other: &Roster) -> Result<bool, RosterError> {
        if other.group != self.group {
            return Err(RosterError::OtherGroup);
        }
        other.verify()?;
        let mut merged = self.clone();
        for admission in &other.admissions {
            merged.add(admission.clone());
        }
        for departure in &other.departures {
            merged.depart(departure.clone());
        }
        if merged.admissions.len() > MEMBER_LIMIT {
            return Err(RosterError::TooManyMembers);
        }
        let changed = merged != *self;
        *self = merged;
        Ok(changed)
    }

    /// Adds a checked admission. Of two admissions of one key the earlier stands, then the one
    /// with the lower issuer, so that every member keeps the same one.
    pub fn admit(&mut self, admission: Admission) -> Result<(), RosterError> {
        if admission.group != self.group {
            return Err(RosterError::OtherGroup);
        }
        admission.check()?;
        if self.admissions.len() >= MEMBER_LIMIT
            && !self
                .admissions
                .iter()
                .any(|known| known.member == admission.member)
        {
            return Err(RosterError::TooManyMembers);
        }
        self.add(admission);
        Ok(())
    }

    fn add(&mut self, admission: Admission) {
        let rank = |a: &Admission| (a.issued_at, a.issuer, a.signature.to_bytes());
        match self
            .admissions
            .iter_mut()
            .find(|known| known.member == admission.member)
        {
            Some(known) if rank(&admission) < rank(known) => *known = admission,
            Some(_) => {}
            None => self.admissions.push(admission),
        }
        self.admissions.sort_by_key(|a| a.member);
    }

    /// Records a checked departure.
    pub fn record_departure(&mut self, departure: Departure) -> Result<(), RosterError> {
        if departure.group != self.group {
            return Err(RosterError::OtherGroup);
        }
        departure.check()?;
        self.depart(departure);
        Ok(())
    }

    fn depart(&mut self, departure: Departure) {
        match self
            .departures
            .iter_mut()
            .find(|known| known.member == departure.member)
        {
            Some(known) if departure.left_at < known.left_at => *known = departure,
            Some(_) => {}
            None => self.departures.push(departure),
        }
        self.departures.sort_by_key(|d| d.member);
    }

    /// The members: admitted through an unbroken line of admissions from the founder, not
    /// departed, and, where two keys claim one machine ID, the later admission. A departed
    /// member's earlier admissions of others still hold.
    pub fn members(&self) -> Vec<Member> {
        let by_key: BTreeMap<PublicKey, &Admission> =
            self.admissions.iter().map(|a| (a.member, a)).collect();
        let mut rooted: BTreeSet<PublicKey> = BTreeSet::new();
        if by_key
            .get(&self.group)
            .is_some_and(|root| root.issuer == self.group)
        {
            rooted.insert(self.group);
        }
        loop {
            let before = rooted.len();
            for admission in &self.admissions {
                if rooted.contains(&admission.issuer) {
                    rooted.insert(admission.member);
                }
            }
            if rooted.len() == before {
                break;
            }
        }
        let departed: BTreeSet<PublicKey> = self.departures.iter().map(|d| d.member).collect();
        let mut by_machine: BTreeMap<&str, &Admission> = BTreeMap::new();
        for admission in &self.admissions {
            if !rooted.contains(&admission.member) || departed.contains(&admission.member) {
                continue;
            }
            let newer = |known: &&Admission| {
                (admission.issued_at, admission.member) > (known.issued_at, known.member)
            };
            if by_machine
                .get(admission.machine_id.as_str())
                .is_none_or(newer)
            {
                by_machine.insert(&admission.machine_id, admission);
            }
        }
        let mut members: Vec<Member> = by_machine
            .into_values()
            .map(|a| Member {
                key: a.member,
                machine_id: a.machine_id.clone(),
                name: a.name.clone(),
                issuer: a.issuer,
                issued_at: a.issued_at,
            })
            .collect();
        // The founder first, then in the order they came.
        members.sort_by_key(|m| (m.key != self.group, m.issued_at, m.key));
        members
    }

    /// The member with this key, if it is one now.
    pub fn member(&self, key: &PublicKey) -> Option<Member> {
        self.members().into_iter().find(|member| member.key == *key)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(n: u8) -> String {
        format!("00000000-0000-4000-8000-0000000000{n:02x}")
    }

    fn names(roster: &Roster) -> Vec<String> {
        roster.members().into_iter().map(|m| m.name).collect()
    }

    struct Group {
        a: SecretKey,
        b: SecretKey,
        c: SecretKey,
        roster: Roster,
    }

    /// a founds, a admits b, b admits c.
    fn group() -> Group {
        let (a, b, c) = (
            SecretKey::generate(),
            SecretKey::generate(),
            SecretKey::generate(),
        );
        let mut roster = Roster::found(&a, &id(1), "a", 10).unwrap();
        let g = roster.group();
        roster
            .admit(Admission::issue(&a, g, b.public(), &id(2), "b", 20).unwrap())
            .unwrap();
        roster
            .admit(Admission::issue(&b, g, c.public(), &id(3), "c", 30).unwrap())
            .unwrap();
        Group { a, b, c, roster }
    }

    /// GROUP-1: a member is one whose admissions lead back to the founder.
    #[test]
    fn members_are_those_admitted_from_the_founder_on() {
        let g = group();
        assert_eq!(names(&g.roster), ["a", "b", "c"]);
        assert_eq!(g.roster.member(&g.c.public()).unwrap().issuer, g.b.public());
    }

    /// GROUP-1: an admission whose issuer nobody admitted counts for nothing, also when two
    /// outsiders admit each other.
    #[test]
    fn an_admission_from_an_outsider_makes_no_member() {
        let mut g = group();
        let (x, y) = (SecretKey::generate(), SecretKey::generate());
        let group = g.roster.group();
        g.roster
            .admit(Admission::issue(&x, group, y.public(), &id(8), "y", 40).unwrap())
            .unwrap();
        g.roster
            .admit(Admission::issue(&y, group, x.public(), &id(9), "x", 41).unwrap())
            .unwrap();
        assert_eq!(names(&g.roster), ["a", "b", "c"]);
    }

    /// GROUP-2: a changed admission, or one signed for another group, is refused and changes
    /// nothing.
    #[test]
    fn a_forged_or_foreign_admission_is_refused() {
        let mut g = group();
        let before = g.roster.clone();
        let stranger = SecretKey::generate();
        let mut forged =
            Admission::issue(&g.a, g.roster.group(), stranger.public(), &id(4), "d", 40).unwrap();
        forged.name = "e".into();
        assert_eq!(g.roster.admit(forged), Err(RosterError::BadSignature));

        let other = Roster::found(&stranger, &id(5), "s", 1).unwrap();
        assert_eq!(g.roster.merge(&other), Err(RosterError::OtherGroup));
        let foreign =
            Admission::issue(&stranger, other.group(), g.c.public(), &id(3), "c", 2).unwrap();
        assert_eq!(g.roster.admit(foreign), Err(RosterError::OtherGroup));
        assert_eq!(g.roster, before);
    }

    /// GROUP-2: a roster from a peer is checked whole before any of it is taken.
    #[test]
    fn a_roster_with_one_bad_part_is_refused_whole() {
        let g = group();
        let mut mine = Roster::found(&g.a, &id(1), "a", 10).unwrap();
        let mut theirs = g.roster.clone();
        theirs.admissions[1].issued_at += 1;
        assert_eq!(mine.merge(&theirs), Err(RosterError::BadSignature));
        assert_eq!(names(&mine), ["a"]);
    }

    /// GROUP-3: rosters merge to the same members in either order, and merging again changes
    /// nothing.
    #[test]
    fn merging_is_the_same_in_either_order() {
        let g = group();
        let group = g.roster.group();
        let d = SecretKey::generate();
        let mut left = g.roster.clone();
        left.admit(Admission::issue(&g.c, group, d.public(), &id(4), "d", 40).unwrap())
            .unwrap();
        let mut right = g.roster.clone();
        right
            .record_departure(Departure::sign(&g.b, group, 50))
            .unwrap();

        let (mut one, mut two) = (left.clone(), right.clone());
        assert!(one.merge(&right).unwrap());
        assert!(two.merge(&left).unwrap());
        assert_eq!(one, two);
        assert_eq!(names(&one), ["a", "c", "d"]);
        assert!(!one.merge(&two).unwrap());
    }

    /// GROUP-4: a departed member is no member, but those it admitted stay.
    #[test]
    fn a_departure_removes_only_the_one_that_left() {
        let mut g = group();
        let group = g.roster.group();
        g.roster
            .record_departure(Departure::sign(&g.b, group, 50))
            .unwrap();
        assert_eq!(names(&g.roster), ["a", "c"]);
        assert!(g.roster.member(&g.b.public()).is_none());
    }

    /// GROUP-4: only the member itself can sign its departure.
    #[test]
    fn nobody_can_sign_anothers_departure() {
        let mut g = group();
        let mut forged = Departure::sign(&g.a, g.roster.group(), 50);
        forged.member = g.b.public();
        assert_eq!(
            g.roster.record_departure(forged),
            Err(RosterError::BadSignature)
        );
        assert_eq!(names(&g.roster), ["a", "b", "c"]);
    }

    /// GROUP-5: a machine that joins again under a new key replaces its earlier self.
    #[test]
    fn a_machine_admitted_again_replaces_its_earlier_key() {
        let mut g = group();
        let again = SecretKey::generate();
        let group = g.roster.group();
        g.roster
            .admit(Admission::issue(&g.a, group, again.public(), &id(3), "c2", 60).unwrap())
            .unwrap();
        assert_eq!(names(&g.roster), ["a", "b", "c2"]);
        assert!(g.roster.member(&g.c.public()).is_none());
    }

    /// GROUP-6: names and machine IDs that could not be shown or matched are refused.
    #[test]
    fn names_and_machine_ids_are_checked() {
        let a = SecretKey::generate();
        assert_eq!(
            Roster::found(&a, &id(1), "two\nlines", 1),
            Err(RosterError::BadName)
        );
        assert_eq!(Roster::found(&a, &id(1), "", 1), Err(RosterError::BadName));
        assert_eq!(
            Roster::found(&a, &id(1), &"n".repeat(65), 1),
            Err(RosterError::BadName)
        );
        assert_eq!(
            Roster::found(&a, "not-an-id", "a", 1),
            Err(RosterError::BadMachineId)
        );
        assert!(Roster::found(&a, &id(1), "办公室 Mac", 1).is_ok());
    }

    /// GROUP-7: a roster survives its JSON form unchanged and still verifies.
    #[test]
    fn a_roster_round_trips_through_json() {
        let g = group();
        let text = serde_json::to_string(&g.roster).unwrap();
        let back: Roster = serde_json::from_str(&text).unwrap();
        assert_eq!(back, g.roster);
        back.verify().unwrap();
    }
}
