//! The sync protocol stores classic age recipients in device records and recovery bundles.

#[expect(deprecated, reason = "existing vaults use X25519 recipient strings")]
pub(crate) type X25519Recipient = age::x25519::Recipient;

#[expect(
    deprecated,
    reason = "new devices must interoperate with existing vault clients"
)]
pub(crate) fn generate_x25519_identity() -> age::x25519::Identity {
    age::x25519::Identity::generate()
}
