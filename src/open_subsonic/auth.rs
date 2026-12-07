//! Per-request OpenSubsonic authentication material.

use age::secrecy::ExposeSecret as _;
use data_encoding::HEXLOWER;
use md5::{Digest as _, Md5};
use zeroize::{Zeroize, Zeroizing};

use super::private_store::{CredentialKind, ServerCredential};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthError {
    RandomFailed,
}

impl std::fmt::Display for AuthError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("request authentication could not be prepared")
    }
}

impl std::error::Error for AuthError {}

/// Authentication query/form fields. Deliberately lacks `Debug` and `Clone`.
pub struct AuthParameters {
    fields: Vec<(String, String)>,
}

impl AuthParameters {
    pub fn fresh(credential: &ServerCredential) -> Result<Self, AuthError> {
        match credential.kind() {
            CredentialKind::ApiKey => Ok(Self {
                fields: vec![(
                    "apiKey".to_owned(),
                    credential.secret().expose_secret().to_owned(),
                )],
            }),
            CredentialKind::Password => {
                let mut salt_bytes = [0_u8; 16];
                getrandom::fill(&mut salt_bytes).map_err(|_| AuthError::RandomFailed)?;
                let salt = HEXLOWER.encode(&salt_bytes);
                let mut token_input = Zeroizing::new(Vec::with_capacity(
                    credential.secret().expose_secret().len() + salt.len(),
                ));
                token_input.extend_from_slice(credential.secret().expose_secret().as_bytes());
                token_input.extend_from_slice(salt.as_bytes());
                let token = HEXLOWER.encode(&Md5::digest(&token_input));
                Ok(Self {
                    fields: vec![
                        (
                            "u".to_owned(),
                            credential
                                .username()
                                .expect("password credentials always have a username")
                                .expose_secret()
                                .to_owned(),
                        ),
                        ("t".to_owned(), token),
                        ("s".to_owned(), salt),
                    ],
                })
            }
        }
    }

    pub(crate) fn fields(&self) -> &[(String, String)] {
        &self.fields
    }
}

impl Drop for AuthParameters {
    fn drop(&mut self) {
        for (name, value) in &mut self.fields {
            name.zeroize();
            value.zeroize();
        }
    }
}

pub(crate) fn common_parameters() -> [(&'static str, &'static str); 3] {
    [("v", "1.16.1"), ("c", "yututui"), ("f", "json")]
}
