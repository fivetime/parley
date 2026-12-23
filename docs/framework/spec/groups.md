# Groups

## Guide

This area covers machines that reach each other without SSH. A group is a set of machines whose people trust each
other: one shows a join code with `parley invite`, another passes it to `parley join`, and `parley leave` takes a
machine out. Members find each other across networks through a relay and connect directly where the networks allow
it. This page covers who is a member, how a machine joins and leaves, how members keep the same list, what one
person may do with the group of the machine they sit at, and what the members' machines may ask of each other: to
list agents and to send them messages, nothing else.

The feature is experimental. [Network](network.md) covers machines connected over SSH, which this area leaves as it
is: a machine connected over SSH acts for the person who connected it and may ask anything, a group member is
another person's machine.

| | Connected over SSH | Member of the group |
| --- | --- | --- |
| Set up with | `parley machine add` and an SSH login | `parley invite` and `parley join` |
| List agents, send messages | yes | yes |
| Start, stop, resume, rename, type, read the screen, attach | yes | no |
| Is told of the other machines | all but the group's | none |
| Requests passed on to further machines | yes | no |
| Started when it is needed | yes, over SSH | no: reachable while its daemon runs |

```mermaid
sequenceDiagram
    participant A as member (parley invite)
    participant R as relay
    participant B as new machine (parley join)
    A->>R: stays connected while its daemon runs
    Note over A: shows a join code: its key, the relay, a token
    B->>R: dials the key in the code
    R-->>A: passes encrypted packets until a direct path is found
    B->>A: token, machine ID, name
    A->>B: the roster, with B's admission signed by A
    Note over A,B: both save the roster in a private file
```

### Rules

1. **GROUP-1** A group is named by the public key of the machine that made it. A member is a key with an admission:
   a statement signed by a member, naming the group, the key, the machine ID and the machine name. The founder signs
   its own. A key is a member only where admissions lead from it back to the founder without a gap.
2. **GROUP-2** A roster from a file or from another machine is checked whole before any of it is used: every part
   must name this group and carry a signature that holds. One bad part refuses the whole roster and changes nothing.
3. **GROUP-3** A roster is the set of admissions and departures a machine knows. Two rosters merge by union, so
   members reach the same list in whatever order they compare, and merging again changes nothing.
4. **GROUP-4** A member leaves by signing its own departure. Nobody can sign another's. The admissions a departed
   member gave earlier still hold.
5. **GROUP-5** Where two keys claim one machine ID, the later admission is the member. A machine that joins again
   after losing its home takes the place of its earlier self.
6. **GROUP-6** A machine name in an admission is 1 to 64 bytes without control characters, and a machine ID has the
   form of a UUID in lower case. A roster holds at most 256 admissions.
7. **GROUP-7** A roster keeps its meaning through its JSON form.
8. **GROUP-10** A join code carries the inviting member's key, the relay it is reached through and a token. It is
   lower-case letters and digits, and reads the same with the spaces, line breaks and capitals that copying adds, or
   given in several pieces. Text that is no join code, a code cut short and a code of a later form are each refused
   with what is wrong, before anything is sent.
9. **GROUP-11** A token is 16 random bytes, compared in constant time, and never shown in debug output.
10. **GROUP-20** A machine keeps its key in the group, the group's relay where it is not a public one, and the roster
    in `framework/group.json` of its Facade home, private to the account and replaced whole on every change. Leaving
    removes the file, and the key with it: a machine that joins again has a new key.
11. **GROUP-21** A saved file whose roster no longer verifies is refused with the reason. It is not read as "no
    group".
12. **GROUP-30** A machine joins by dialing the key in the code through the code's relay and showing the token, its
    machine ID and its name. The transport proves each side's key to the other before either reads a byte, so the
    inviter signs an admission for the key that actually called.
13. **GROUP-31** The inviter answers with its roster. The machine that joined checks that the roster verifies and
    that both it and the inviter are members, saves it, and only then counts as joined. The inviter reports who
    joined.
14. **GROUP-32** A token lets a machine in only while its invitation stands. Without an invitation, after it ended,
    after its time and with the code of an earlier invitation the caller is refused, and nothing is saved on its
    side.
15. **GROUP-33** One invitation lets in any number of machines while it stands.
16. **GROUP-34** A caller whose name or machine ID cannot stand in a roster is refused by the inviter.
17. **GROUP-35** Two members compare rosters in one exchange: the caller sends its roster, the answerer merges it and
    answers with the result, the caller merges that. Both save what they learned before they report it.
18. **GROUP-36** The answerer merges before it decides whether the caller is a member, because the caller may carry
    the very admission that makes it one. Every part is signed, so it is true whoever carries it.
19. **GROUP-37** A roster goes only to a member. A caller that is none after the merge is refused and learns nothing,
    also where it shows the group's own roster.
20. **GROUP-38** A member that leaves signs its departure, sends it to every other member that answers within the
    call's time, removes its file and stops answering. It reports how many members it told.
21. **GROUP-39** A member that was away learns of a departure at its next comparison with any member that knows.
22. **GROUP-40** A member that starts again from its saved file has the same key and is the same member.
23. **GROUP-41** A call to a member that is not running fails within 15 seconds and says so. Nothing is queued.
24. **GROUP-42** An invitation that is held stands on from that moment; one that ran out cannot be held.
25. **GROUP-50** Only a person at the machine, in a terminal or the editor, reads or changes its group. Agents, MCP
    clients and other machines are refused.
26. **GROUP-51** A member answers its group for as long as its daemon runs: a daemon that starts with a saved group
    starts the member. A machine whose daemon is not running cannot be reached, and nothing wakes it.
27. **GROUP-52** An invitation stands for 20 seconds after `parley invite` last asked about it and for at most 10
    minutes in all. A command that was stopped therefore leaves no open invitation.
28. **GROUP-53** A machine is in one group at a time. `parley join` on a member is refused and names
    `parley leave`.
29. **GROUP-43** A session is a lasting two-way stream between two members. Each end names the other from the key the
    transport proved. It ends for both when either end lets go of it.
30. **GROUP-44** A session is for a member the answering machine knows. A machine it has not heard of gets none;
    the two compare rosters first.
31. **GROUP-45** A relay set with `group_relay` is checked against the certificates this computer trusts, so a
    relay somebody runs with a certificate they signed themselves works once the computer trusts it. The
    public relays are checked against the list built into the program.
32. **GROUP-70** Over a session the two daemons speak as they do over SSH, with one check before: the machine at the
    other end must introduce itself with the machine ID its key was admitted for.
33. **GROUP-71** A group member adds a machine only where no SSH connection reaches it. A machine that is both is
    reached over SSH, with everything a person may do there.
34. **GROUP-72** A machine connected over SSH is not told of the group's machines.
35. **GROUP-73** A group member is told of this machine alone, without its connections, and speaks for itself
    alone: what its table says of other machines is dropped.
36. **GROUP-74** A group member may read this machine's agent list, watch it, send a message to an agent here, and
    make the calls that carry a message's outcome back. Every other call and watch is refused, among them start,
    stop, resume, rename, remove, type, screen, attach, status and the list of saved sessions.
37. **GROUP-75** A group member asks in its own machine's name and of this machine. A request that names another
    machine as its caller is refused, and so is one to pass on, in either direction.
38. **GROUP-76** A session with a group member is not this daemon's work and does not keep it running; it stays
    open for as long as both daemons run for other reasons.
39. **GROUP-77** What goes back to a group member holds this machine's agents alone, each with who it is and its
    state, without its folder, arguments, screen title, session, process ID and last words.
40. **GROUP-78** In the first 3 seconds after the member started, `parley list`, `parley machine list` and a send
    wait until there is a session with every member that answered, so a command given to a daemon that just started
    sees the group.
41. **GROUP-79** Every member opens one session to every other member that runs, so two members that both run
    have two, and either carries what they say to each other. A member looks for members it has no session to when
    it starts, when the roster changes, 2 seconds after a session it opened ended, and every 60 seconds. A member
    that starts again is the same machine in a new boot: its sessions take the place of the earlier boot's.
42. **GROUP-80** A daemon that stops in order closes its sessions and its member, so the others know at once.
43. **GROUP-60** The member table shows each machine's name, its short ID and who invited it, marks this machine, and
    cannot be drawn outside its cells by a name.
44. **GROUP-61** `parley invite` makes the group where there is none and says so, shows the code and the command that
    uses it, and prints each machine that joins.
45. **GROUP-62** A refused join says "The join code is no longer valid" and how to get a new one.
46. **GROUP-63** `parley join` without a code prints its help page and exits 2.
47. **GROUP-64** `parley leave` says whether every other machine knows, or how many do.
48. **GROUP-65** `parley machine list` shows the group below the machines: every member with whether it is this
    machine, online or not running, and who invited it. The machine table itself holds only members that run.

### Why it works this way

- **Admissions, not a shared secret.** A shared group key would have to be handed to every member and could not be
  taken back from one that left. Signed admissions need no secret but each machine's own key, and show who let
  whom in.
- **No machine is in charge.** Every member can invite. A group therefore survives any member going away, and there
  is no server that holds it.
- **Nobody removes another.** With no machine in charge, a removal could not be told from an attack by one member on
  another, and a machine that is away would not hear of it. To exclude a machine, the others leave and form a new
  group.
- **A new key for every membership.** A key that was in a group can never be confused with a member of another
  group made by the same machine.
- **Two kinds of machine.** A machine a person connected over SSH is that person's own: they could log in to it
  anyway. A group member belongs to somebody else, who was let in to talk, not to run things. So the two do not
  mix: a member is told nothing of the SSH machines and reaches nothing through this one.
- **The receiving machine decides.** What a member may ask is checked where the request arrives, against the
  machine the transport proved, so a changed or older program at the other end gains nothing.
- **A session from each side.** A member that starts again reaches the others at once, while they may still hold
  the sessions of the process that is gone and cannot reach its new one. With one session a pair, the two would
  have to agree which of them opens it, and the one chosen is the wrong one half of the time.
- **The relay is not trusted.** It passes encrypted packets and sees network addresses and keys, not content. A
  group can name its own with `group_relay` ([settings](interfaces/settings.md)); the code carries it, so only the
  founder sets it.

### Not done

- No forwarding: a member does not reach the machines another member connected over SSH.
- No administrators, no removal of another machine, no more than one group per machine.
- No messages kept for a machine that is not running, and nothing starts it: a member is reachable while its daemon
  runs, which is while it has agents or was used in the last half minute.
- The public relays are the transport library's makers', who describe them as for development and testing.

## Reference

### Rules

| ID | Rule (EARS, RFC 2119) | Implementation | Test | Status |
| --- | --- | --- | --- | --- |
| GROUP-1 | THE roster MUST count a key as a member only WHERE admissions lead from it to the founder's self-signed admission. | `framework/crates/group/src/roster.rs` `Roster::members()` | `framework/crates/group/src/roster.rs` `members_are_those_admitted_from_the_founder_on`, `an_admission_from_an_outsider_makes_no_member` | implemented |
| GROUP-2 | WHEN a roster arrives, THE machine MUST verify every part's group and signature before using any, and MUST leave its own roster unchanged on refusal. | `framework/crates/group/src/roster.rs` `Roster::verify()`, `Roster::merge()` | `framework/crates/group/src/roster.rs` `a_forged_or_foreign_admission_is_refused`, `a_roster_with_one_bad_part_is_refused_whole` | implemented |
| GROUP-3 | THE merge of two rosters MUST be their union, the same in either order and unchanged when repeated. | `framework/crates/group/src/roster.rs` `Roster::merge()` | `framework/crates/group/src/roster.rs` `merging_is_the_same_in_either_order` | implemented |
| GROUP-4 | THE roster MUST accept a departure only with the departing member's own signature, and MUST keep the admissions that member gave. | `framework/crates/group/src/roster.rs` `Departure::check()`, `Roster::members()` | `framework/crates/group/src/roster.rs` `a_departure_removes_only_the_one_that_left`, `nobody_can_sign_anothers_departure` | implemented |
| GROUP-5 | WHERE two member keys carry one machine ID, THE roster MUST count the later admission. | `framework/crates/group/src/roster.rs` `Roster::members()` | `framework/crates/group/src/roster.rs` `a_machine_admitted_again_replaces_its_earlier_key` | implemented |
| GROUP-6 | THE roster MUST refuse a name that is empty, longer than 64 bytes or holds a control character, a machine ID that is not a lower-case UUID, and more than 256 admissions. | `framework/crates/group/src/roster.rs` `valid_name()`, `valid_machine_id()`, `MEMBER_LIMIT` | `framework/crates/group/src/roster.rs` `names_and_machine_ids_are_checked` | implemented; the limit of 256 has no test |
| GROUP-7 | THE roster MUST read back from its JSON form unchanged. | `framework/crates/group/src/roster.rs` `Roster` | `framework/crates/group/src/roster.rs` `a_roster_round_trips_through_json` | implemented |
| GROUP-10 | THE join code MUST read back however it was copied, and what is no code MUST be refused with its reason before anything is sent. | `framework/crates/group/src/code.rs` `JoinCode` | `framework/crates/group/src/code.rs` `a_code_reads_back_however_it_was_copied`, `what_is_no_code_is_refused`; `framework/tests/tests/groups.rs` `join_refuses_what_it_cannot_use` | implemented |
| GROUP-11 | THE token MUST be compared without regard to where it differs and MUST NOT appear in debug output. | `framework/crates/group/src/code.rs` `Token` | `framework/crates/group/src/code.rs` `a_token_matches_only_itself` | implemented; the timing is not measured |
| GROUP-20 | THE machine MUST keep its membership in a private file replaced whole, and MUST remove it on leaving. | `framework/crates/group/src/state.rs` `Membership` | `framework/crates/group/src/state.rs` `a_membership_reads_back_and_is_private`, `a_removed_membership_is_gone` | implemented |
| GROUP-21 | IF the saved roster does not verify, THEN THE machine MUST refuse the file with the reason. | `framework/crates/group/src/state.rs` `Membership::load()` | `framework/crates/group/src/state.rs` `a_damaged_file_is_refused` | implemented |
| GROUP-30 | WHEN a machine shows a standing invitation's token, THE inviter MUST sign an admission for the key the transport proved. | `framework/crates/group/src/node.rs` `Shared::admit()`, `Node::join()` | `framework/crates/group/src/node.rs` `a_machine_with_the_code_joins`; `framework/tests/tests/groups.rs` `a_machine_joins_with_the_code_another_shows` | implemented |
| GROUP-31 | THE joining machine MUST verify the roster, find itself and the inviter in it and save it before it counts as joined; THE inviter MUST report the new member. | `framework/crates/group/src/node.rs` `Node::join()`, `Event::Joined` | as GROUP-30 | implemented |
| GROUP-32 | IF no invitation stands for the token shown, THEN THE inviter MUST refuse, and THE caller MUST save nothing. | `framework/crates/group/src/node.rs` `Shared::admit()` | `framework/crates/group/src/node.rs` `a_code_works_only_while_its_invitation_stands`; `framework/tests/tests/groups.rs` `a_code_ends_with_the_command_that_showed_it` | implemented |
| GROUP-33 | WHILE an invitation stands, THE inviter MUST admit every machine that shows its token. | `framework/crates/group/src/node.rs` `Shared::admit()` | `framework/crates/group/src/node.rs` `one_invitation_admits_several_machines` | implemented |
| GROUP-34 | IF the caller's name or machine ID is not valid, THEN THE inviter MUST refuse it. | `framework/crates/group/src/node.rs` `Shared::admit()` | `framework/crates/group/src/node.rs` `a_machine_with_a_bad_name_is_not_admitted` | implemented |
| GROUP-35 | WHEN two members compare, each MUST merge the other's roster and save a change before reporting it. | `framework/crates/group/src/node.rs` `Node::compare_with()`, `Shared::compare()`, `Shared::change()` | `framework/crates/group/src/node.rs` `members_that_never_met_compare_rosters` | implemented |
| GROUP-36 | THE answerer MUST merge the caller's roster before it decides whether the caller is a member. | `framework/crates/group/src/node.rs` `Shared::compare()` | as GROUP-35 | implemented |
| GROUP-37 | IF the caller is no member after the merge, THEN THE answerer MUST refuse it and MUST NOT send its roster. | `framework/crates/group/src/node.rs` `Shared::compare()` | `framework/crates/group/src/node.rs` `a_stranger_gets_no_roster` | implemented |
| GROUP-38 | WHEN a member leaves, it MUST send its departure to the members that answer, remove its file and stop answering. | `framework/crates/group/src/node.rs` `Node::leave()` | `framework/crates/group/src/node.rs` `a_member_that_leaves_is_gone_for_all`; `framework/tests/tests/groups.rs` `a_member_leaves_and_joins_again` | implemented |
| GROUP-39 | WHEN a member compares with one that knows a departure, it MUST learn it. | `framework/crates/group/src/roster.rs` `Roster::merge()` | `framework/crates/group/src/node.rs` `a_member_that_leaves_is_gone_for_all` | implemented |
| GROUP-40 | WHEN a member starts from its saved file, it MUST have the same key. | `framework/crates/group/src/node.rs` `Node::start()` | `framework/crates/group/src/node.rs` `a_restarted_member_is_the_same_member` | implemented |
| GROUP-41 | IF a member does not answer, THEN THE call MUST fail within 15 s and change nothing. | `framework/crates/group/src/node.rs` `call()`, `CALL_TIMEOUT` | `framework/crates/group/src/node.rs` `a_member_that_is_not_running_cannot_be_reached` (4 s in tests) | implemented |
| GROUP-42 | WHEN a standing invitation is held, it MUST stand on from then; one that ran out MUST stay ended. | `framework/crates/group/src/node.rs` `Node::hold_invitation()`, `Node::invitation_left()` | `framework/crates/group/src/node.rs` `an_invitation_stands_while_it_is_held` | implemented |
| GROUP-43 | A session MUST name each end from the proven key and MUST end for both ends when one releases it. | `framework/crates/group/src/node.rs` `Node::open_session()`, `Shared::accept_session()`, `Line` | `framework/crates/group/src/node.rs` `members_talk_over_a_session` | implemented |
| GROUP-44 | IF the caller is no member the answering machine knows, THEN it MUST get no session. | `framework/crates/group/src/node.rs` `Shared::accept_session()` | `framework/crates/group/src/node.rs` `only_a_known_member_gets_a_session` | implemented |
| GROUP-45 | WHERE `group_relay` is set, THE member MUST verify the relay with the operating system's trusted certificates. | `framework/crates/group/src/node.rs` `bind()` | none; tried by hand in simulated networks with a relay whose certificate a test authority signed | implemented |
| GROUP-50 | THE daemon MUST answer group calls only for a local terminal or editor. | `framework/crates/daemon/src/group.rs` `Daemon::group_call()`; `framework/crates/base/src/protocol/api_v1/daemon/registry.rs` `operations!` | none | implemented |
| GROUP-51 | WHEN a daemon starts with a saved group, it MUST start the member. | `framework/crates/daemon/src/lib.rs` `start_and_serve()`; `framework/crates/daemon/src/group.rs` `Group::start_saved()` | `framework/tests/tests/groups.rs` `a_member_leaves_and_joins_again` (a member started on demand); none for the start with the daemon | implemented |
| GROUP-52 | THE invitation MUST stand 20 s after the inviting command last asked and at most 10 minutes. | `framework/crates/daemon/src/group.rs` `Daemon::group_status()`, `INVITATION_HOLD`; `framework/crates/facade/src/group.rs` `invite()` | `framework/tests/tests/groups.rs` `a_code_ends_with_the_command_that_showed_it`; none for the 10 minutes | implemented |
| GROUP-53 | IF the machine is in a group, THEN `group.join` MUST be refused. | `framework/crates/daemon/src/group.rs` `Daemon::group_join()` | `framework/tests/tests/groups.rs` `join_refuses_what_it_cannot_use` | implemented |
| GROUP-60 | THE member table MUST line up its columns and keep each name on one line. | `framework/crates/facade/src/group.rs` `member_table()` | `framework/crates/facade/src/group.rs` `the_member_table_lines_up`, `a_name_cannot_break_the_table` | implemented |
| GROUP-61 | `parley invite` MUST say when it made the group, show the code and the joining command, and print each machine that joins. | `framework/crates/facade/src/group.rs` `invite()` | `framework/tests/tests/groups.rs` `a_machine_joins_with_the_code_another_shows` | implemented |
| GROUP-62 | A refused join MUST say that the code is no longer valid and name `parley invite`. | `framework/crates/group/src/node.rs` `Refusal` | `framework/tests/tests/groups.rs` `a_code_ends_with_the_command_that_showed_it` | implemented |
| GROUP-63 | `parley join` without a code MUST print its help page and exit 2. | `framework/crates/facade/src/cli.rs` `parse_from()` | `framework/tests/tests/groups.rs` `join_refuses_what_it_cannot_use`; `framework/tests/tests/help.rs` | implemented |
| GROUP-64 | `parley leave` MUST say how many of the other machines know. | `framework/crates/facade/src/group.rs` `leave()` | `framework/tests/tests/groups.rs` `a_member_leaves_and_joins_again` | implemented |
| GROUP-65 | `parley machine list` MUST list every member of the group with its state below the machine table. | `framework/crates/facade/src/group.rs` `roster_section()`; `framework/crates/facade/src/machine/roster.rs` `list()` | `framework/crates/facade/src/group.rs` `the_group_section_says_which_members_run`; `framework/tests/tests/groups.rs` `a_machine_that_left_is_gone_from_the_lists` | implemented |
| GROUP-70 | IF the machine at the other end introduces itself with another machine ID than its key was admitted for, THEN THE daemon MUST refuse the session. | `framework/crates/daemon/src/network/mod.rs` `Network::group_session()`; `framework/crates/daemon/src/network/wire.rs` `welcome()` | `framework/crates/daemon/src/network/tests.rs` `a_member_that_is_another_machine_than_admitted_gets_no_session`, `a_group_member_and_this_machine_learn_of_each_other_alone` | implemented |
| GROUP-71 | WHERE a machine is reached by a session that is not a group's, THE daemon MUST route to it there. | `framework/crates/daemon/src/network/topology.rs` `Topology::select()` | `framework/crates/daemon/src/network/tests.rs` `a_machine_connected_over_ssh_is_not_reached_through_the_group` | implemented |
| GROUP-72 | THE daemon MUST NOT advertise a machine reached through the group to a machine that is not a member. | `framework/crates/daemon/src/network/topology.rs` `Topology::table_for()` | `framework/crates/daemon/src/network/tests.rs` `a_group_member_and_this_machine_learn_of_each_other_alone` | implemented |
| GROUP-73 | THE daemon MUST advertise to a member its own row alone, without connections, and MUST keep of a member's table that member's row alone. | `framework/crates/daemon/src/network/topology.rs` `Topology::table_for()`, `Topology::validate_table()` | as GROUP-72 | implemented |
| GROUP-74 | THE daemon MUST refuse a member every call but `internal.agent_records`, `agent.send`, `internal.deliver_notice`, `internal.command_reply` and `internal.ensure_route`, and every watch but `agents`. | `framework/crates/daemon/src/network/group.rs` `admit()`, `CALLS` | `framework/crates/daemon/src/network/group.rs` `a_member_lists_agents_and_sends_messages_and_nothing_else`; `framework/crates/daemon/src/network/tests.rs` `a_member_gets_the_agent_list_and_no_other_operation`; `framework/tests/tests/groups.rs` `members_list_each_others_agents_and_send_them_messages` | implemented |
| GROUP-75 | IF a member's request names another machine as caller or a route beyond this machine, THEN THE daemon MUST refuse it; THE daemon MUST NOT pass a request on to a member. | `framework/crates/daemon/src/network/group.rs` `admit()`; `framework/crates/daemon/src/network/mod.rs` `Network::receive()` | `framework/crates/daemon/src/network/group.rs` `a_member_asks_only_for_itself_and_only_this_machine`; `framework/crates/daemon/src/network/tests.rs` `a_member_gets_the_agent_list_and_no_other_operation` | implemented |
| GROUP-76 | THE session with a member MUST NOT count as the daemon's work and MUST NOT close for being idle. | `framework/crates/daemon/src/network/mod.rs` `Network::reserve()`, `Network::group_session()` | none | implemented |
| GROUP-77 | THE answer to a member MUST hold this machine's agents alone, each with the fields of `SHOWN` and an empty folder and argument list. | `framework/crates/daemon/src/network/group.rs` `trim()` | `framework/crates/daemon/src/network/group.rs` `a_member_is_shown_who_the_agents_are_and_no_more`; `framework/tests/tests/groups.rs` `members_list_each_others_agents_and_send_them_messages` | implemented |
| GROUP-78 | WHILE the member started less than 3 s ago, a local `agent.list`, `machine.list` and `agent.send` MUST wait for a session with every member that answered. | `framework/crates/daemon/src/group.rs` `Group::settled()`; `framework/crates/daemon/src/service.rs` `call_reporting()` | `framework/tests/tests/groups.rs` `a_member_that_starts_again_is_with_its_group_again` | implemented |
| GROUP-79 | THE member MUST open a session to every other member it has none to, at its start, on a roster change, 2 s after one ended and every 60 s; a session of a new boot MUST replace those of the earlier boot. | `framework/crates/daemon/src/group.rs` `Keeping`; `framework/crates/daemon/src/network/mod.rs` `Network::end_group_sessions_of_earlier_boots()` | `framework/crates/daemon/src/network/tests.rs` `a_member_s_new_boot_takes_the_place_of_its_earlier_one`; `framework/tests/tests/groups.rs` `a_member_that_starts_again_is_with_its_group_again` | implemented; the retry times have no test |
| GROUP-80 | WHEN the daemon stops in order, it MUST close its sessions and its member. | `framework/crates/daemon/src/lib.rs` `announce_machine_sleeping()`; `framework/crates/daemon/src/group.rs` `Group::close()` | none | implemented |

### Pitfalls

- A home router simulated with Linux `masquerade` answers unsolicited packets unless its input chain drops them, and
  then never lets a hole be punched; the simulation in the prototype's `netsim.sh` drops them.
- Machines that join within the same second are listed in the order of their keys, so a test must not expect an
  order among them.
- A machine that was ended without closing leaves its sessions open at the other members for about 30 seconds,
  and for that long they cannot open a new one to it: the transport still sends to its old address. The machine
  itself reaches them at once, which is why each member opens its own session (GROUP-79).
- Two members that both run have two sessions. The table uses the first; do not take two for a fault.
- A test that stops `parley invite` with an interrupt hangs where its runner has the tests ignore that signal, as
  a shell does for what it starts in the background. `Inviting::stop` in `groups.rs` ends the command after 2 s.
- Every home of a scenario test is on one computer, so agents of two homes share IDs such as `a1`. Once the homes
  are in one group a bare ID is ambiguous; a test names the machine too.
- `parley invite` and `parley leave` act without arguments. The help test runs every other command bare and expects
  its page, so a new command of this kind belongs in that test's `defaults`.

### Inconsistencies and open questions

- A member's daemon logs a line when a member does not answer, once for each silence; `parley` shows a person
  nothing about which members are not reachable.
- Notices of agents that end or fail cross a group like messages do (`internal.deliver_notice`). They can only
  concern an agent the member itself started, which a member cannot do here, so only the failed-send notice occurs.
- Tried by hand in simulated networks (namespaces with NAT routers and a relay): two machines joined, listed and
  exchanged messages in every case. On one LAN, behind two ordinary routers, and with one machine on a public
  address they went direct and worked with the relay stopped. With symmetric NAT or blocked UDP on one or both
  sides they need the relay; after it stopped and returned they exchanged messages again within 15 to 65 seconds.
- Not tried yet on Windows or on macOS.
