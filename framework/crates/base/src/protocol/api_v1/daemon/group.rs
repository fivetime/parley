//! Calls about this machine's group: machines that reach each other without SSH.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// One member of the group as this machine knows it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct GroupMember {
    pub machine_id: String,
    pub name: String,
    /// The member's public key in the group.
    pub key: String,
    /// Whether this is the machine that answers.
    pub local: bool,
    /// The name of the member that let this one in; absent for the machine that made the group.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub invited_by: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GroupStatusArgs {
    /// Set by the command that shows the join code: its invitation stands only while that
    /// command keeps asking, so a command that was stopped leaves no open invitation.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hold_invitation: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct GroupStatusResult {
    /// The members, the founder first; empty where this machine is in no group.
    pub members: Vec<GroupMember>,
    /// Seconds for which this machine's invitation still stands; absent where none does.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub inviting_seconds: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct GroupInviteResult {
    /// The text another machine passes to `join`.
    pub code: String,
    /// Seconds for which the code lets machines in.
    pub seconds: u64,
    /// Whether this call made the group.
    pub founded: bool,
    pub members: Vec<GroupMember>,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GroupJoinArgs {
    pub code: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct GroupJoinResult {
    pub members: Vec<GroupMember>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct GroupLeaveResult {
    /// The other members when this machine left.
    pub members: u32,
    /// How many of them answered and know now; the rest hear it from those.
    pub told: u32,
}
