//! `parley invite`, `join` and `leave`: this machine's group.

use std::{
    collections::BTreeSet,
    time::{Duration, Instant},
};

use facade_base::api_v1::NoArgs;
use facade_base::api_v1::daemon::{
    GroupEndInvitation, GroupInvite, GroupJoin, GroupJoinArgs, GroupLeave, GroupMember,
    GroupStatus, GroupStatusArgs,
};

use crate::single_line;
use facade_base::api_v1::daemon_client::DaemonClient;

/// The members as a table: the name, the short machine ID as `machine list` shows it, and who
/// let each in.
pub(crate) fn member_table(members: &[GroupMember]) -> String {
    let short = |id: &str| id.chars().take(8).collect::<String>();
    let rows: Vec<[String; 3]> = members
        .iter()
        .map(|member| {
            let name = single_line(&member.name);
            [
                if member.local {
                    format!("{name} (this machine)")
                } else {
                    name
                },
                short(&member.machine_id),
                member
                    .invited_by
                    .as_deref()
                    .map_or("-".to_owned(), single_line),
            ]
        })
        .collect();
    let head = ["Name", "ID", "Invited by"];
    let width = |column: usize| {
        rows.iter()
            .map(|row| row[column].chars().count())
            .chain([head[column].len()])
            .max()
            .unwrap_or(0)
    };
    let (first, second) = (width(0), width(1));
    let line = |cells: [&str; 3]| {
        format!("{:first$}   {:second$}   {}", cells[0], cells[1], cells[2])
            .trim_end()
            .to_owned()
    };
    std::iter::once(line(head))
        .chain(rows.iter().map(|row| line([&row[0], &row[1], &row[2]])))
        .collect::<Vec<_>>()
        .join("\n")
}

fn minutes(seconds: u64) -> String {
    match seconds.div_ceil(60) {
        1 => "1 minute".to_owned(),
        minutes => format!("{minutes} minutes"),
    }
}

/// Shows a join code and stays while machines join with it. The invitation stands only while
/// this command asks about it, so stopping the command ends it.
pub(crate) fn invite(daemon: &mut DaemonClient) -> anyhow::Result<()> {
    daemon.disable_auto_reconnect();
    let invited = daemon.call::<GroupInvite>(NoArgs {})?;
    if invited.founded {
        println_or_end!("Created a group with this machine.");
    }
    println_or_end!(
        "Join code, valid for {} while this command runs:\n\n  {}\n\nOn the other machine, run:\n  parley join {}\n\nWaiting for machines to join. Press Ctrl-C to stop.",
        minutes(invited.seconds),
        invited.code,
        invited.code
    );
    let mut known: BTreeSet<String> = invited.members.into_iter().map(|m| m.key).collect();
    let before = known.len();
    let end = Instant::now() + Duration::from_secs(invited.seconds);
    loop {
        std::thread::sleep(Duration::from_secs(1));
        let status = daemon.call::<GroupStatus>(GroupStatusArgs {
            hold_invitation: true,
        })?;
        for member in &status.members {
            if known.insert(member.key.clone()) {
                println_or_end!("{} joined.", single_line(&member.name));
            }
        }
        if status.inviting_seconds.is_none() || Instant::now() >= end {
            break;
        }
    }
    daemon.call::<GroupEndInvitation>(NoArgs {})?;
    println_or_end!(
        "The join code has expired. {}",
        match known.len() - before {
            0 => "No machine joined.".to_owned(),
            1 => "1 machine joined.".to_owned(),
            joined => format!("{joined} machines joined."),
        }
    );
    Ok(())
}

pub(crate) fn join(daemon: &mut DaemonClient, code: Vec<String>) -> anyhow::Result<()> {
    daemon.disable_auto_reconnect();
    // A code copied in pieces arrives as several words.
    let joined = daemon.call::<GroupJoin>(GroupJoinArgs {
        code: code.concat(),
    })?;
    println_or_end!(
        "Joined the group.\n\n{}\n\nRun 'parley list' to see the agents on these machines.",
        member_table(&joined.members)
    );
    Ok(())
}

pub(crate) fn leave(daemon: &mut DaemonClient) -> anyhow::Result<()> {
    daemon.disable_auto_reconnect();
    let left = daemon.call::<GroupLeave>(NoArgs {})?;
    let told = match (left.members, left.told) {
        (0, _) => "It had no other machines.".to_owned(),
        (all, told) if all == told => "Every other machine knows.".to_owned(),
        (all, told) => format!(
            "{told} of {all} other machines know now; the others learn it when they next meet one of them."
        ),
    };
    println_or_end!("Left the group. {told}");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn member(name: &str, id: &str, local: bool, invited_by: Option<&str>) -> GroupMember {
        GroupMember {
            machine_id: id.to_owned(),
            name: name.to_owned(),
            key: name.to_owned(),
            local,
            invited_by: invited_by.map(str::to_owned),
        }
    }

    /// GROUP-60: the member table lines up its columns, marks this machine, shows the short
    /// machine ID and leaves no trailing spaces.
    #[test]
    fn the_member_table_lines_up() {
        let table = member_table(&[
            member(
                "office",
                "a825c51b-0000-4000-8000-000000000001",
                false,
                None,
            ),
            member(
                "laptop",
                "05a4191c-0000-4000-8000-000000000002",
                true,
                Some("office"),
            ),
        ]);
        assert_eq!(
            table,
            "Name                    ID         Invited by\n\
             office                  a825c51b   -\n\
             laptop (this machine)   05a4191c   office"
        );
    }

    /// GROUP-60: a name with a line break or an escape cannot draw outside its cell.
    #[test]
    fn a_name_cannot_break_the_table() {
        let table = member_table(&[member("a\nb\u{1b}[31m", "a825c51b-0", false, None)]);
        assert_eq!(table.lines().count(), 2);
        assert!(!table.contains('\u{1b}'));
    }

    #[test]
    fn minutes_are_counted_up() {
        assert_eq!(
            (minutes(600), minutes(60), minutes(61), minutes(5)),
            (
                "10 minutes".into(),
                "1 minute".into(),
                "2 minutes".into(),
                "1 minute".into()
            )
        );
    }
}
