use age::secrecy::ExposeSecret;

use serde::{Deserialize, Serialize};

use super::*;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct TestPayload {
    label: String,
    sequence: u64,
}

fn payload() -> TestPayload {
    TestPayload {
        label: "private state".to_owned(),
        sequence: 42,
    }
}

#[test]
fn device_material_round_trips_without_debug_leaks() {
    let material = DeviceSecretMaterial::generate_for("device-a").unwrap();
    let record = material.public_record();
    assert!(material.matches_public_record(&record));
    record.validate().unwrap();

    let age_secret = material.age_identity_secret();
    let signing_secret = material.signing_key_secret_b64();
    let rehydrated =
        DeviceSecretMaterial::from_encoded("device-a", age_secret, &signing_secret).unwrap();
    assert!(rehydrated.matches_public_record(&record));

    let rendered = format!("{material:?}");
    assert!(rendered.contains("[REDACTED]"));
    assert!(!rendered.contains(age_secret_for_assertion(&rehydrated).expose_secret()));
    assert!(!rendered.contains(signing_secret.expose_secret()));
}

#[test]
fn exact_public_key_matching_rejects_aliases_and_edits() {
    let material = DeviceSecretMaterial::generate_for("device-a").unwrap();
    let mut record = material.public_record();
    record.identity.age_recipient = record.identity.age_recipient.to_uppercase();
    assert!(!material.matches_public_record(&record));
    assert_eq!(record.validate(), Err(VaultError::InvalidAgeRecipient));
}

#[test]
fn pairing_code_proof_and_scrypt_seal_round_trip() {
    let code = generate_pairing_code().unwrap();
    assert_eq!(
        code.expose_secret()
            .bytes()
            .filter(|byte| *byte != b'-')
            .count(),
        26
    );
    let reparsed = PairingCode::parse(&code.expose_secret().to_ascii_lowercase()).unwrap();
    assert_eq!(reparsed.expose_secret(), code.expose_secret());
    assert!(!format!("{code:?}").contains(code.expose_secret()));

    let proof = pairing_proof_b64(&code, b"joiner public keys").unwrap();
    verify_pairing_proof(&code, b"joiner public keys", &proof).unwrap();
    assert_eq!(
        verify_pairing_proof(&code, b"different keys", &proof),
        Err(VaultError::PairingProofFailed)
    );

    let object = seal_pairing_json(&code, &payload()).unwrap();
    assert_eq!(
        open_pairing_json::<TestPayload>(&code, &object).unwrap(),
        payload()
    );
    let wrong_code = generate_pairing_code().unwrap();
    assert_eq!(
        open_pairing_json::<TestPayload>(&wrong_code, &object),
        Err(VaultError::DecryptionFailed)
    );
}

fn age_secret_for_assertion(material: &DeviceSecretMaterial) -> SecretString {
    material.age_identity_secret()
}
