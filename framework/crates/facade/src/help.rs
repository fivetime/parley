//! The public Shell help pages and their usage examples.

pub(crate) struct Page {
    pub(crate) path: &'static str,
    intro: &'static str,
    pub(crate) usage: &'static str,
    examples: &'static str,
    details: &'static str,
}

impl Page {
    pub(crate) fn render(&self, machine: &str) -> String {
        let details = self.details.replace("{machine}", machine);
        format!(
            "{}\n\n{}\n\nExamples\n{}\n\n{details}\n",
            self.intro, self.usage, self.examples
        )
    }

    pub(crate) fn first_example(&self) -> &'static str {
        self.examples
            .lines()
            .next()
            .expect("help page has an example")
            .trim_start()
    }
}

pub(crate) fn page(path: &str) -> Option<&'static Page> {
    PAGES.iter().find(|page| page.path == path)
}

const START: Page = Page {
    path: "start",
    intro: r#"Start an agent with a coding CLI.

Put Facade Framework options before the CLI name. Everything after the
CLI name is passed to that CLI unchanged. Use the CLI's own options for
the model, reasoning level, and prompt.

For well-known CLIs you can leave out 'start': 'parley -d -n Nova claude'
is the same as 'parley start -d -n Nova claude'.

Each CLI decides whether it trusts the working directory. If it asks in
the background, 'parley list' shows 'Waiting for you'; run
'parley attach <AGENT>' to answer, or start with '--trust'.

Run 'parley status' to see the CLIs you can start."#,
    usage: r#"Usage: parley start [OPTIONS] <CLI> [CLI_ARGS]..."#,
    examples: r#"  parley start codex
  parley start grok
  parley start kiro-cli
  parley start -d -n Nova codex --model gpt-6.2-sol
  parley start --machine devbox --workdir /work/app -d codex
  parley start -d --workdir /work/new-app --trust claude
  parley claude"#,
    details: r#"Arguments
  <CLI>          Built-in CLI command or configured name (e.g. claude, codex)
  [CLI_ARGS]...  Arguments passed to the CLI unchanged

Options
  -n, --name <NAME>          Agent name (default: auto-assigned)
      --machine <MACHINE>    Machine to run on (default: {machine})
      --workdir <DIRECTORY>  Working directory (default: current directory
                             locally, login directory remotely)
      --worktree <BRANCH>    Create a Git worktree and a new branch from HEAD
      --trust                Trust the working directory, so the CLI does not
                             ask. Some CLIs remember this. It does not skip
                             permission prompts (default: the CLI decides)
      --allow-takeover       Let other agents type and press keys in this
                             agent's terminal, which also lets them answer
                             its permission prompts (default: only you can)
  -d, --detach               Start in the background
  -h, --help                 Show help"#,
};

pub(crate) const PAGES: &[Page] = &[
    Page {
        path: "",
        intro: r#"Run AI coding agents that can collaborate across your machines.

Start Claude Code, Codex, or another coding CLI. Agents can start other
agents, exchange messages, read terminal output, and type in terminals
across connected machines. They keep running in the background, and you
can attach at any time to watch or interact with them.

Agents in other applications can join through MCP as guests to exchange
messages with agents managed by Facade Framework."#,
        usage: r#"Usage: parley [OPTIONS] [COMMAND]"#,
        examples: r#"  parley start codex
  parley list
  parley attach Nova
  parley start --machine devbox -d codex
  parley -d -n Nova --workdir /work/app --trust claude"#,
        details: r#"Agents
  start     Start an agent
  stop      Stop running agents
  list      List running agents and connected guests
  resume    List or resume ended agents and saved sessions
  rename    Rename an agent or guest

Interact
  attach    Open a running agent's terminal
  send      Send a message to an agent or guest
  screen    Read an agent's terminal output
  type      Type text or press keys in an agent's terminal

System
  status    Show Facade Framework or agent status
  machine   Connect and manage machines over SSH
  upgrade   Upgrade Facade Framework

Group (experimental)
  invite    Show a code that lets machines join the group
  join      Join a group with a code
  leave     Leave the group

Options
  -h, --help     Show help
  -V, --version  Show version

Start options (put them before the CLI name)
  -d, --detach               Start in the background
  -n, --name <NAME>          Name the agent
      --machine <MACHINE>    Run on another machine
      --workdir <DIRECTORY>  Work in this directory
      --worktree <BRANCH>    Work in a new Git worktree
      --trust                Trust the working directory (default: the CLI
                             decides)
      --allow-takeover       Let other agents type into its terminal
                             (default: only you can)

Run 'parley <COMMAND> --help' for examples and options.
Learn more at https://github.com/fivetime/parley"#,
    },
    START,
    Page {
        path: "stop",
        intro: r#"Stop one or more running agents.

Stopping an agent keeps its record, final screen, and any saved session.
Use 'parley screen' to read its final output or 'parley resume' to
resume a saved session.

Facade Framework cannot stop guests. They are skipped when stopping
all agents on a machine or across machines."#,
        usage: r#"Usage:
  parley stop <AGENT>...
  parley stop --local
  parley stop --machine <MACHINE>
  parley stop --all"#,
        examples: r#"  parley stop Nova
  parley stop a1 a2@devbox
  parley stop --local
  parley stop --machine devbox
  parley stop --all"#,
        details: r#"Arguments
  <AGENT>...  Agent addresses (e.g. a1@devbox), IDs, or unique names

Options
      --local              Stop all running agents on this machine
      --machine <MACHINE>  Stop all running agents on the specified machine
      --all                Stop all running agents across reachable machines
  -h, --help               Show help"#,
    },
    Page {
        path: "list",
        intro: r#"List running agents and connected guests.

By default, the list includes agents and guests across reachable
machines, newest first. Facade Framework connects as needed without
waking sleeping machines.

Use 'parley resume' to find ended agents and saved sessions."#,
        usage: r#"Usage: parley list [--local | --machine <MACHINE>]"#,
        examples: r#"  parley list
  parley list --local
  parley list --machine devbox"#,
        details: r#"Options
      --local              List local agents and guests without using SSH
      --machine <MACHINE>  List agents and guests on the specified machine
  -h, --help               Show help"#,
    },
    Page {
        path: "resume",
        intro: r#"List or resume ended agents and saved sessions.

With no arguments, the command lists resumable ended agents across
reachable machines and saved CLI sessions in the current directory.
Pass an agent address or session ID from the list to resume it in this
terminal. Add '-d' to resume in the background.

Press Ctrl+] to detach and leave the agent running in the background."#,
        usage: r#"Usage:
  parley resume [--local | --machine <MACHINE>]
  parley resume [-d|--detach] [--trust] [--allow-takeover] <REFERENCE>"#,
        examples: r#"  parley resume
  parley resume --local
  parley resume --machine devbox
  parley resume a5@laptop
  parley resume 7f3e9a1c
  parley resume -d a5@laptop"#,
        details: r#"Arguments
  <REFERENCE>  Ended agent address, agent ID, unique name, or session ID

Options
      --local              List resumable agents and sessions on this machine
      --machine <MACHINE>  List resumable agents on the specified machine
      --trust              Trust the agent's working directory, so the CLI
                           does not ask (default: the CLI decides)
      --allow-takeover     Let other agents type into its terminal
                           (default: only you can)
  -d, --detach             Resume in the background
  -h, --help               Show help"#,
    },
    Page {
        path: "rename",
        intro: r#"Rename an agent or connected guest.

You can rename running or ended agents. Only the display name changes;
the address stays the same.

Running agents and connected guests take priority over ended agents
with the same name."#,
        usage: r#"Usage: parley rename <AGENT> <NAME>"#,
        examples: r#"  parley rename Nova review
  parley rename a5@laptop "Shell review""#,
        details: r#"Arguments
  <AGENT>  Agent or guest address, ID, or unique name
  <NAME>   New name

Options
  -h, --help  Show help"#,
    },
    Page {
        path: "attach",
        intro: r#"Open a running agent's terminal.

You can watch the output and type directly in this terminal. Attached
terminals share a screen size, using the smallest width and height
among them. The size updates when an attached terminal is resized.

Scroll with the mouse wheel, or with Shift+Page Up and Shift+Page Down.
Use Alt instead of Shift if your terminal app keeps those keys. To leave
the mouse to your terminal app, set "mouse" to false in facade.json.

Press Ctrl+] to detach and leave the agent running in the background."#,
        usage: r#"Usage: parley attach <AGENT>"#,
        examples: r#"  parley attach Nova
  parley attach a5@laptop"#,
        details: r#"Arguments
  <AGENT>  Running agent address, ID, or unique name

Options
  -h, --help  Show help"#,
    },
    Page {
        path: "send",
        intro: r#"Send a message to a running agent or connected guest.

By default, the command returns after the message is saved in the
recipient's inbox. Use '-w' to wait until the message is submitted in
the agent's terminal or read by the guest. Use '-r' to wait for a reply,
and '-t' to set the total wait time in seconds.

Messages can contain up to 8,000 characters and 540 lines."#,
        usage: r#"Usage: parley send [OPTIONS] <RECIPIENT> <TEXT>"#,
        examples: r#"  parley send Nova "Check the build"
  parley send -w Nova "Check the build"
  parley send -r -t 120 a5@laptop "Run the tests and reply""#,
        details: r#"Arguments
  <RECIPIENT>  Running agent or connected guest address, ID, or unique name
  <TEXT>       Message text

Options
  -w, --wait-delivery      Wait for delivery
  -r, --wait-reply         Wait for a reply and print its text
  -t, --timeout <SECONDS>  Total wait time, from 1 to 300 seconds (default: 30)
  -h, --help               Show help"#,
    },
    Page {
        path: "screen",
        intro: r#"Read an agent's recent terminal output.

The output includes the last lines of the screen and scrollback as
plain text. You can read output from running or ended agents.

Running agents take priority over ended agents with the same name."#,
        usage: r#"Usage: parley screen [-n|--lines <N>] <AGENT>"#,
        examples: r#"  parley screen Nova
  parley screen -n 200 a5@laptop"#,
        details: r#"Arguments
  <AGENT>  Agent address, ID, or unique name

Options
  -n, --lines <N>  Number of lines, from 1 to 2,000 (default: 50)
  -h, --help       Show help"#,
    },
    Page {
        path: "type",
        intro: r#"Type text or press keys in a running agent's terminal.

Use '-k' to press a key. Text and keys are sent in the order you specify.
Put text that contains spaces in quotes.

Use 'parley send' to send a complete message without overwriting a draft.
Use 'parley type' to edit a draft, navigate menus, or answer prompts."#,
        usage: r#"Usage: parley type <AGENT> (<TEXT> | -k <KEY>)..."#,
        examples: r#"  parley type Nova "hello world"
  parley type Nova -k Down -k Enter
  parley type Nova "hello" -k Enter "again" -k Enter"#,
        details: r#"Arguments
  <AGENT>  Running agent address, ID, or unique name
  <TEXT>   Text to type

Options
  -k, --key <KEY>  Press a key (up to 100 keys per command): Enter, Esc,
                   Tab, Shift+Tab, Backspace, Delete, Up, Down, Left,
                   Right, Home, End, PageUp, PageDown, Space, Ctrl+A to
                   Ctrl+Z, or a single character
  -h, --help       Show help"#,
    },
    Page {
        path: "status",
        intro: r#"Show Facade Framework or agent status.

With no arguments, the command shows this machine, your saved machines,
and the CLIs each can start. Facade Framework starts on those machines
if it is not already running.

Pass an agent address, ID, or name to see its status, working directory,
and launch details. Running agents and connected guests take priority
over ended agents with the same name."#,
        usage: r#"Usage: parley status [AGENT]"#,
        examples: r#"  parley status
  parley status Nova
  parley status a5@laptop"#,
        details: r#"Arguments
  [AGENT]  Agent or guest address, ID, or unique name

Options
  -h, --help  Show help"#,
    },
    Page {
        path: "machine",
        intro: r#"Connect and manage machines over SSH."#,
        usage: r#"Usage: parley machine <COMMAND>"#,
        examples: r#"  parley machine add --bidirectional devbox
  parley machine connect devbox
  parley machine list"#,
        details: r#"Commands
  add      Connect to a machine over SSH and save the connection
  connect  Connect over SSH while this command runs
  list     List this machine and known remote machines
  remove   Remove a saved SSH connection
  rename   Rename a machine

Options
  -h, --help  Show help

Run 'parley machine <COMMAND> --help' for examples and options."#,
    },
    Page {
        path: "machine add",
        intro: r#"Connect to a remote machine over SSH and save the connection.

SSH runs in this terminal so you can confirm the host key or enter a
password. Facade Framework installs a dedicated SSH key when needed
for passwordless reconnection, and installs or upgrades itself on the
remote machine.

Add '--bidirectional' to let the other machine connect back to this
machine. Facade Framework authorizes, verifies, and saves that connection.

Put Facade Framework options before SSH options and the destination.
The SSH options and destination are passed to ssh unchanged.

If the machine's address changes, run this command again with its new
address. If you used '--home' before, use it again with the same path.
The path must be absolute; '~' is not expanded on the remote machine."#,
        usage: r#"Usage: parley machine add [OPTIONS] <SSH_ARGS>..."#,
        examples: r#"  parley machine add --bidirectional devbox
  parley machine add devbox
  parley machine add user@devbox
  parley machine add -p 2222 -i ~/.ssh/work user@devbox"#,
        details: r#"Arguments
  <SSH_ARGS>...  SSH options and destination, passed directly to ssh

Options
      --home <PATH>    Remote Facade Framework data folder
                       (default: ~/.facade; specify an absolute path)
      --bidirectional  Allow the other machine to connect back
  -h, --help           Show help"#,
    },
    Page {
        path: "machine connect",
        intro: r#"Connect to a remote machine temporarily over SSH.

SSH runs in this terminal, and the connection stays open while this
command runs. Press Ctrl+C to disconnect. The connection is not saved.

This command does not install or upgrade Facade Framework.
Use 'parley machine add' to install it and save the connection.

Put '--home' before SSH options and the destination. The SSH options
and destination are passed to ssh unchanged. If you specify '--home',
use an absolute path; '~' is not expanded on the remote machine."#,
        usage: r#"Usage: parley machine connect [--home <PATH>] <SSH_ARGS>..."#,
        examples: r#"  parley machine connect devbox
  parley machine connect -p 2222 user@devbox"#,
        details: r#"Arguments
  <SSH_ARGS>...  SSH options and destination, passed directly to ssh

Options
      --home <PATH>  Remote Facade Framework data folder
                     (default: ~/.facade; specify an absolute path)
  -h, --help         Show help"#,
    },
    Page {
        path: "machine list",
        intro: r#"List this machine and known remote machines.

The list shows each machine's name, ID, connection status,
Facade Framework version, connection route, and whether its SSH
connection is saved."#,
        usage: r#"Usage: parley machine list"#,
        examples: r#"  parley machine list"#,
        details: r#"Options
  -h, --help  Show help"#,
    },
    Page {
        path: "machine remove",
        intro: r#"Remove a saved SSH connection.

This removes the saved connection and the Facade Framework SSH key
this machine installed on the other machine.

Add '--bidirectional' to also remove the return connection and the
other machine's Facade Framework SSH access to this machine.
Agents on both machines keep running."#,
        usage: r#"Usage: parley machine remove [--bidirectional] <MACHINE>"#,
        examples: r#"  parley machine remove devbox
  parley machine remove 9a0d44b2
  parley machine remove --bidirectional devbox"#,
        details: r#"Arguments
  <MACHINE>  Machine name or ID from 'parley machine list'

Options
      --bidirectional  Remove the saved connection and Facade Framework
                       SSH access on both machines
  -h, --help           Show help"#,
    },
    Page {
        path: "machine rename",
        intro: r#"Rename a machine.

Names can contain lowercase letters, digits, and hyphens ('-')."#,
        usage: r#"Usage: parley machine rename <MACHINE> <NAME>"#,
        examples: r#"  parley machine rename devbox lab
  parley machine rename 9a0d44b2 devbox-east"#,
        details: r#"Arguments
  <MACHINE>  Machine name or ID from 'parley machine list'
  <NAME>     New machine name

Options
  -h, --help  Show help"#,
    },
    Page {
        path: "upgrade",
        intro: r#"Upgrade Facade Framework.

By default, the command checks for the latest stable release and
installs it if it is newer than your installed version. Otherwise,
nothing is downloaded.

Use '--version' to choose a release; it must also be newer than your
installed version. Running agents keep running during the upgrade."#,
        usage: r#"Usage: parley upgrade [--version X.Y.Z]"#,
        examples: r#"  parley upgrade
  parley upgrade --version 0.0.4"#,
        details: r#"Options
      --version X.Y.Z  Upgrade to this release if it is newer
  -h, --help           Show help"#,
    },
    Page {
        path: "invite",
        intro: r#"Show a code that lets other machines join this machine's group.

A group connects machines without SSH, across networks: its members see
each other's running agents and exchange messages with them. Members
cannot start, stop or control agents on each other's machines.

The first invitation creates the group. The code is valid for 10
minutes while this command runs, and for any number of machines. Give
it only to machines you trust: every member can invite others.

This feature is experimental. Machines meet through a relay, which
sees their network addresses but not what they exchange. To use your
own relay, name it as the group relay in facade.json before the
first invitation."#,
        usage: r#"Usage: parley invite"#,
        examples: r#"  parley invite"#,
        details: r#"Options
  -h, --help  Show help"#,
    },
    Page {
        path: "join",
        intro: r#"Join a group with a code from 'parley invite'.

Run 'parley invite' on a machine in the group, then run this command
with the code it shows. Afterwards 'parley list' shows the agents
running on the group's machines, and 'parley send' reaches them.

A machine is in one group at a time."#,
        usage: r#"Usage: parley join <CODE>"#,
        examples: r#"  parley join ae6u...q"#,
        details: r#"Arguments
  <CODE>  Join code from 'parley invite'

Options
  -h, --help  Show help"#,
    },
    Page {
        path: "leave",
        intro: r#"Leave the group.

The other machines are told, and this machine forgets the group. To
come back, join again with a new code.

Nobody can remove another machine. To exclude one, the others leave
and form a new group."#,
        usage: r#"Usage: parley leave"#,
        examples: r#"  parley leave"#,
        details: r#"Options
  -h, --help  Show help"#,
    },
];
