//! The join code: what a machine needs to reach the member that invites it.

use std::str::FromStr;

use data_encoding::BASE32_NOPAD;
use iroh::{PublicKey, RelayUrl, SecretKey};

/// The secret half of a join code. Whoever shows it to the inviter while the invitation
/// stands is let in.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Token([u8; Token::LENGTH]);

impl Token {
    pub const LENGTH: usize = 16;

    /// A new random token.
    pub fn generate() -> Self {
        // A fresh secret key is 32 bytes from the system's random source, and the one such
        // source this crate's dependencies expose.
        let random = SecretKey::generate().to_bytes();
        let mut token = [0; Self::LENGTH];
        token.copy_from_slice(&random[..Self::LENGTH]);
        Self(token)
    }

    pub fn as_bytes(&self) -> &[u8; Self::LENGTH] {
        &self.0
    }

    /// Compares without stopping at the first differing byte, so that timing tells a guesser
    /// nothing.
    pub fn matches(&self, shown: &[u8]) -> bool {
        shown.len() == Self::LENGTH
            && self
                .0
                .iter()
                .zip(shown)
                .fold(0, |differ, (a, b)| differ | (a ^ b))
                == 0
    }
}

impl std::fmt::Debug for Token {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Token(..)")
    }
}

/// A decoded join code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JoinCode {
    pub inviter: PublicKey,
    pub token: Token,
    /// The relay through which the inviter can be reached.
    pub relay: RelayUrl,
}

/// Why a join code could not be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CodeError {
    /// Not a join code at all, or damaged in copying.
    Unreadable,
    /// A join code of a form this build does not know.
    NewerForm,
}

impl std::fmt::Display for CodeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Unreadable => "This is not a complete join code.",
            Self::NewerForm => "This join code was made by a newer build.",
        })
    }
}

impl std::error::Error for CodeError {}

const FORM: u8 = 1;
/// A relay address longer than this is no address a code carries.
const RELAY_LIMIT: usize = 200;

impl std::fmt::Display for JoinCode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut bytes = vec![FORM];
        bytes.extend_from_slice(self.inviter.as_bytes());
        bytes.extend_from_slice(self.token.as_bytes());
        bytes.extend_from_slice(self.relay.as_str().as_bytes());
        f.write_str(&BASE32_NOPAD.encode(&bytes).to_ascii_lowercase())
    }
}

impl FromStr for JoinCode {
    type Err = CodeError;

    fn from_str(text: &str) -> Result<Self, CodeError> {
        // Copied text gains spaces, line breaks and capitals; none of them carry meaning.
        let compact: String = text
            .chars()
            .filter(|c| !c.is_whitespace())
            .map(|c| c.to_ascii_uppercase())
            .collect();
        let bytes = BASE32_NOPAD
            .decode(compact.as_bytes())
            .map_err(|_| CodeError::Unreadable)?;
        let (&form, rest) = bytes.split_first().ok_or(CodeError::Unreadable)?;
        // Any text of the right letters decodes to something: only what is long enough to be a
        // code is taken for one of another form.
        if rest.len() <= 32 + Token::LENGTH || rest.len() > 32 + Token::LENGTH + RELAY_LIMIT {
            return Err(CodeError::Unreadable);
        }
        if form != FORM {
            return Err(CodeError::NewerForm);
        }
        let (key, rest) = rest.split_at(32);
        let (token, relay) = rest.split_at(Token::LENGTH);
        let inviter = PublicKey::try_from(key).map_err(|_| CodeError::Unreadable)?;
        let mut held = [0; Token::LENGTH];
        held.copy_from_slice(token);
        let relay = std::str::from_utf8(relay)
            .ok()
            .and_then(|relay| relay.parse().ok())
            .ok_or(CodeError::Unreadable)?;
        Ok(Self {
            inviter,
            token: Token(held),
            relay,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn code() -> JoinCode {
        JoinCode {
            inviter: SecretKey::generate().public(),
            token: Token::generate(),
            relay: "https://relay.example.org/".parse().unwrap(),
        }
    }

    /// GROUP-10: a join code reads back as written, also with the spaces, line breaks and
    /// capitals that copying adds.
    #[test]
    fn a_code_reads_back_however_it_was_copied() {
        let code = code();
        let text = code.to_string();
        assert!(
            text.chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        );
        assert_eq!(text.parse::<JoinCode>().unwrap(), code);
        let (head, tail) = text.split_at(20);
        let copied = format!("  {}\n {} ", head.to_ascii_uppercase(), tail);
        assert_eq!(copied.parse::<JoinCode>().unwrap(), code);
    }

    /// GROUP-10: text that is no join code, a cut-off code and a code of a later form each say
    /// what is wrong.
    #[test]
    fn what_is_no_code_is_refused() {
        let text = code().to_string();
        assert_eq!("".parse::<JoinCode>(), Err(CodeError::Unreadable));
        assert_eq!(
            "hello there!".parse::<JoinCode>(),
            Err(CodeError::Unreadable)
        );
        assert_eq!("hello".parse::<JoinCode>(), Err(CodeError::Unreadable));
        assert_eq!(text[..40].parse::<JoinCode>(), Err(CodeError::Unreadable));
        let mut bytes = BASE32_NOPAD
            .decode(text.to_ascii_uppercase().as_bytes())
            .unwrap();
        bytes[0] = 2;
        assert_eq!(
            BASE32_NOPAD.encode(&bytes).parse::<JoinCode>(),
            Err(CodeError::NewerForm)
        );
        bytes[0] = 1;
        bytes.truncate(1 + 32 + Token::LENGTH);
        assert_eq!(
            BASE32_NOPAD.encode(&bytes).parse::<JoinCode>(),
            Err(CodeError::Unreadable)
        );
    }

    /// GROUP-11: a token matches only itself, and two invitations never share one.
    #[test]
    fn a_token_matches_only_itself() {
        let (one, two) = (Token::generate(), Token::generate());
        assert!(one.matches(one.as_bytes()));
        assert!(!one.matches(two.as_bytes()));
        assert!(!one.matches(&one.as_bytes()[..15]));
        assert!(!one.matches(&[]));
        assert_eq!(format!("{one:?}"), "Token(..)");
    }
}
