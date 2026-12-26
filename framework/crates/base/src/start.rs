//! Shared launch commands and terminal colors. The daemon can receive an omitted folder.
//! The keeper gets the resolved folder.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// Private launch context, excluded from the CLI's environment by the daemon.
pub const LAUNCH_CONTEXT: &str = "FACADE_LAUNCH_CONTEXT";
const UNATTENDED: &str = "FACADE_LAUNCH_UNATTENDED";
const TRUST: &str = "FACADE_LAUNCH_TRUST";
const TAKEOVER: &str = "FACADE_LAUNCH_TAKEOVER";

/// What a person chose for a launch on Shell's command line.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LaunchChoices {
    /// `-d`: the launch goes to the background.
    pub unattended: bool,
    /// `--trust`: the person trusts the folder the CLI starts in.
    pub trust: bool,
    /// `--allow-takeover`: other agents may type into this agent's terminal.
    pub takeover: bool,
}

impl LaunchChoices {
    /// Carries the choices in the launch environment, in place of any it holds.
    pub fn carry(self, env: &mut BTreeMap<String, String>) {
        for (name, chosen) in [
            (UNATTENDED, self.unattended),
            (TRUST, self.trust),
            (TAKEOVER, self.takeover),
        ] {
            if chosen {
                env.insert(name.into(), "1".into());
            } else {
                env.remove(name);
            }
        }
    }

    /// Takes the private entries out of the environment before it is used to launch a CLI.
    pub fn take(env: &mut BTreeMap<String, String>) -> Self {
        let mut chosen = |name| env.remove(name).as_deref() == Some("1");
        Self {
            unattended: chosen(UNATTENDED),
            trust: chosen(TRUST),
            takeover: chosen(TAKEOVER),
        }
    }

    /// Whether the launch environment asks for `--allow-takeover`, which it keeps.
    pub fn asks_for_takeover(env: &BTreeMap<String, String>) -> bool {
        env.get(TAKEOVER).is_some_and(|chosen| chosen == "1")
    }
}

/// The reported subset of a terminal's colors as 8-bit sRGB triples.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct LaunchColors {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub foreground: Option<[u8; 3]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub background: Option<[u8; 3]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cursor: Option<[u8; 3]>,
    #[serde(default, skip_serializing_if = "empty_ansi_palette")]
    pub ansi: [Option<[u8; 3]>; 16],
}

fn empty_ansi_palette(colors: &[Option<[u8; 3]>; 16]) -> bool {
    colors.iter().all(Option::is_none)
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct TerminalContext {
    terminal_colors: LaunchColors,
}

/// Carries a nonempty color sample in the launch environment.
pub fn carry_terminal_colors(env: &mut BTreeMap<String, String>, colors: &LaunchColors) {
    if *colors == LaunchColors::default() {
        env.remove(LAUNCH_CONTEXT);
        return;
    }
    let context = TerminalContext {
        terminal_colors: *colors,
    };
    env.insert(
        LAUNCH_CONTEXT.into(),
        serde_json::to_string(&context).expect("the terminal context is JSON"),
    );
}

/// Removes the reserved entry and returns its colors if valid and nonempty.
pub fn take_terminal_colors(env: &mut BTreeMap<String, String>) -> Option<LaunchColors> {
    let entry = env.remove(LAUNCH_CONTEXT)?;
    let context: TerminalContext = serde_json::from_str(&entry).ok()?;
    let colors = context.terminal_colors;
    (colors != LaunchColors::default()).then_some(colors)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StartCommand<F> {
    pub program: String,
    pub args: Vec<String>,
    pub folder: F,
}

impl<F> StartCommand<F> {
    /// Splits a legacy command vector. An empty vector leaves an empty program for the
    /// receiving operation to refuse.
    pub fn from_words(command: Vec<String>, folder: F) -> Self {
        let mut words = command.into_iter();
        let program = words.next().unwrap_or_default();
        Self {
            program,
            args: words.collect(),
            folder,
        }
    }

    /// The old wire formats put the program before the CLI's arguments.
    pub fn into_words(self) -> (Vec<String>, F) {
        let command = std::iter::once(self.program).chain(self.args).collect();
        (command, self.folder)
    }
}
