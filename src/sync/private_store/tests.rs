use std::sync::atomic::{AtomicU64, Ordering};

use age::secrecy::{ExposeSecret, SecretString};

use crate::personal_state::{
    CausalStamp, DeviceRecord, Dot, Operation, OperationEnvelope, OperationOrigin, VersionVector,
    append_operation_as, legacy_state, plan_join_import,
};
use crate::sync::{
    CheckpointAnchor, MembershipAnchor, MembershipChain, RecoveryKit, SignedCheckpoint,
    SignedMembershipRoot,
};

use super::*;

static TEST_DIRECTORY_SEQUENCE: AtomicU64 = AtomicU64::new(0);

struct TestDirectory(PathBuf);

impl TestDirectory {
    fn new() -> Self {
        let sequence = TEST_DIRECTORY_SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "ytt-private-store-{}-{sequence}",
            std::process::id()
        ));
        crate::util::safe_fs::ensure_private_dir(&path).expect("create private test directory");
        Self(path)
    }

    fn store(&self) -> PrivateStore {
        PrivateStore::new(self.0.join("sync-private-v1.json")).expect("private store path")
    }

    #[cfg(unix)]
    fn path(&self) -> PathBuf {
        self.0.join("sync-private-v1.json")
    }
}

impl Drop for TestDirectory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn material(device_id: &str) -> DeviceSecretMaterial {
    DeviceSecretMaterial::generate_for(device_id).expect("device material")
}

struct PendingLedgerFixture {
    snapshot: PrivateStoreSnapshot,
    checkpoint: SignedCheckpoint,
    state: PersonalStateV2,
}

fn pending_ledger_fixture() -> PendingLedgerFixture {
    let kit = RecoveryKit::generate("dataset-test", None).expect("recovery kit");
    let device = material("device-a");
    let device_record = DeviceRecord {
        device_id: DeviceId::new(device.device_id()).expect("device id"),
        name: "Device A".to_owned(),
        revoked: false,
        public_identity: Some(device.public_identity()),
    };
    let recovery_signing_key = kit.signing_key().expect("recovery signing key");
    let root = SignedMembershipRoot::create(
        "dataset-test",
        kit.recovery_recipient(),
        &recovery_signing_key,
        device_record.clone(),
    )
    .expect("membership root");
    let root_hash = root.hash().expect("root hash");
    let membership = MembershipChain::new(root);
    let state = initial_state(&device_record);
    let checkpoint = SignedCheckpoint::create(
        membership,
        &MembershipAnchor::RootHash(root_hash.clone()),
        device_record.device_id,
        device.signing_key(),
        &CheckpointAnchor::default(),
        state.clone(),
    )
    .expect("signed checkpoint");
    let snapshot = PrivateStoreSnapshot::pending_ledger_commit(
        device,
        kit.recovery_recipient(),
        kit.recovery_verifying_key()
            .expect("recovery verifying key"),
        root_hash,
        &checkpoint,
    )
    .expect("pending snapshot");
    PendingLedgerFixture {
        snapshot,
        checkpoint,
        state,
    }
}

fn pending_ledger_snapshot() -> PrivateStoreSnapshot {
    pending_ledger_fixture().snapshot
}

fn initial_state(device: &DeviceRecord) -> PersonalStateV2 {
    let dot = Dot {
        device_id: device.device_id.clone(),
        sequence: 1,
    };
    let mut state = PersonalStateV2::empty("dataset-test".to_owned()).expect("empty state");
    state.operations.push(OperationEnvelope {
        operation_id: "initial-device".to_owned(),
        stamp: CausalStamp {
            dot: dot.clone(),
            observed: VersionVector::default(),
            recorded_at_unix: 0,
        },
        origin: OperationOrigin::Local,
        operation: Operation::AddDevice {
            device: device.clone(),
        },
    });
    state.version_vector.observe(&dot);
    crate::personal_state::refresh_device_registry(&mut state).expect("device registry");
    state.normalize().expect("normalized state");
    state
}

#[test]
fn owner_only_round_trip_preserves_keys_anchors_and_credential() {
    let directory = TestDirectory::new();
    let store = directory.store();
    let mut snapshot = pending_ledger_snapshot();
    let expected_public = snapshot.device().public_record();
    snapshot.set_credential(
        VaultCredential::password(
            "webdav-user",
            SecretString::from("correct horse battery staple"),
        )
        .expect("credential"),
    );

    store.create(&mut snapshot).expect("create");
    assert_eq!(snapshot.revision(), 1);
    store
        .create(&mut snapshot)
        .expect("idempotent create readback");
    assert_eq!(snapshot.revision(), 1);
    let mut loaded = store.load().expect("load");
    assert_eq!(loaded.revision(), 1);
    assert_eq!(loaded.dataset_id(), "dataset-test");
    assert_eq!(loaded.device().public_record(), expected_public);
    assert_eq!(loaded.enrollment(), EnrollmentState::PendingLedgerCommit);
    assert_eq!(
        loaded.credential().expect("credential").kind(),
        VaultCredentialKind::Password
    );
    assert_eq!(
        loaded
            .credential()
            .expect("credential")
            .username()
            .expect("username")
            .expose_secret(),
        "webdav-user"
    );
    assert_eq!(
        loaded
            .credential()
            .expect("credential")
            .secret()
            .expose_secret(),
        "correct horse battery staple"
    );
    store.save(&mut loaded).expect("idempotent unchanged save");
    assert_eq!(loaded.revision(), 1);

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(directory.path())
            .expect("metadata")
            .permissions()
            .mode()
            & 0o7777;
        assert_eq!(mode, 0o600);
    }
}

#[test]
fn setup_activation_accepts_a_contiguous_local_non_membership_suffix() {
    let mut fixture = pending_ledger_fixture();
    fixture
        .snapshot
        .confirm_setup_recovery("e".repeat(SHA256_HEX_BYTES))
        .expect("confirm setup recovery");
    let device_id = DeviceId::new(fixture.snapshot.device_id()).expect("device id");
    let first = append_operation_as(
        &fixture.state,
        &device_id,
        Operation::SetAvoidArtist {
            artist_key: "first-local".to_owned(),
            avoid: true,
        },
        10,
    )
    .expect("first local operation");
    let candidate = append_operation_as(
        &first,
        &device_id,
        Operation::SetAvoidArtist {
            artist_key: "second-local".to_owned(),
            avoid: true,
        },
        11,
    )
    .expect("second local operation");
    let expected_hash = fixture.checkpoint.hash().expect("checkpoint hash");

    fixture
        .snapshot
        .mark_active_after_setup(&fixture.checkpoint, &candidate)
        .expect("activate setup extension");
    assert_eq!(fixture.snapshot.enrollment(), EnrollmentState::Active);
    assert_eq!(
        fixture.snapshot.checkpoint_hash(),
        Some(expected_hash.as_str())
    );
}

#[test]
fn setup_activation_rejects_foreign_membership_and_tampered_operations() {
    let fixture = pending_ledger_fixture();
    let device_id = DeviceId::new(fixture.snapshot.device_id()).expect("device id");
    let local = append_operation_as(
        &fixture.state,
        &device_id,
        Operation::SetAvoidArtist {
            artist_key: "local".to_owned(),
            avoid: true,
        },
        10,
    )
    .expect("local operation");

    let mut foreign = local.clone();
    foreign
        .operations
        .iter_mut()
        .find(|operation| matches!(operation.operation, Operation::SetAvoidArtist { .. }))
        .expect("local addition")
        .origin = OperationOrigin::WebDav;
    assert_setup_activation_rejected(fixture, foreign);

    let fixture = pending_ledger_fixture();
    let device_id = DeviceId::new(fixture.snapshot.device_id()).expect("device id");
    let membership = append_operation_as(
        &fixture.state,
        &device_id,
        Operation::RevokeDevice {
            device_id: device_id.clone(),
        },
        10,
    )
    .expect("membership operation");
    assert_setup_activation_rejected(fixture, membership);

    let fixture = pending_ledger_fixture();
    let mut tampered = fixture.state.clone();
    tampered.operations[0].stamp.recorded_at_unix += 1;
    tampered.normalize().expect("structurally valid tamper");
    assert_setup_activation_rejected(fixture, tampered);
}

fn assert_setup_activation_rejected(mut fixture: PendingLedgerFixture, candidate: PersonalStateV2) {
    fixture
        .snapshot
        .confirm_setup_recovery("e".repeat(SHA256_HEX_BYTES))
        .expect("confirm setup recovery");
    assert_eq!(
        fixture
            .snapshot
            .mark_active_after_setup(&fixture.checkpoint, &candidate),
        Err(VaultError::InvalidPrivateStore)
    );
    assert_eq!(
        fixture.snapshot.enrollment(),
        EnrollmentState::PendingLedgerCommit
    );
}

#[test]
fn pending_pairing_rejects_invalid_or_out_of_state_context() {
    assert!(
        PrivateStoreSnapshot::pending_approval("Dataset-Test", material("device-invalid")).is_err()
    );
    let mut pending =
        PrivateStoreSnapshot::pending_approval("dataset-test", material("device-pending"))
            .expect("pending approval");
    assert!(
        pending
            .set_pending_pairing("../invite", "a".repeat(32))
            .is_err()
    );
    assert!(
        pending
            .set_pending_pairing("invite-01", "A".repeat(32))
            .is_err()
    );
    pending
        .set_pending_pairing("invite-01", "a".repeat(32))
        .expect("valid context");
    pending
        .set_pending_pairing("invite-01", "a".repeat(32))
        .expect("idempotent context");
    assert!(
        pending
            .set_pending_pairing("invite-02", "b".repeat(32))
            .is_err()
    );

    let mut pending_ledger = pending_ledger_snapshot();
    assert!(
        pending_ledger
            .set_pending_pairing("invite-01", "a".repeat(32))
            .is_err()
    );
    assert!(pending_ledger.pending_pairing().unwrap().is_none());
}

#[test]
fn device_and_recovery_keys_must_be_distinct() {
    let fixture = pending_ledger_fixture();
    let PendingLedgerFixture {
        snapshot,
        checkpoint,
        ..
    } = fixture;
    let device_identity = snapshot.device.public_identity();
    let recovery_verifying_key = snapshot
        .recovery_verifying_key()
        .expect("recovery verifying key")
        .to_owned();
    let membership_root_hash = snapshot
        .membership_root_hash()
        .expect("membership root")
        .to_owned();
    assert!(
        PrivateStoreSnapshot::pending_ledger_commit(
            snapshot.device,
            device_identity.age_recipient,
            recovery_verifying_key,
            membership_root_hash,
            &checkpoint,
        )
        .is_err()
    );

    let fixture = pending_ledger_fixture();
    let PendingLedgerFixture {
        snapshot,
        checkpoint,
        ..
    } = fixture;
    let device_identity = snapshot.device.public_identity();
    let recovery_recipient = snapshot
        .recovery_recipient()
        .expect("recovery recipient")
        .to_owned();
    let membership_root_hash = snapshot
        .membership_root_hash()
        .expect("membership root")
        .to_owned();
    assert!(
        PrivateStoreSnapshot::pending_ledger_commit(
            snapshot.device,
            recovery_recipient,
            device_identity.ed25519_verifying_key,
            membership_root_hash,
            &checkpoint,
        )
        .is_err()
    );
}

#[test]
fn enrollment_and_checkpoint_transitions_are_explicit_and_monotonic() {
    let directory = TestDirectory::new();
    let store = directory.store();
    let fixture = pending_ledger_fixture();
    let mut snapshot = fixture.snapshot;
    store.create(&mut snapshot).expect("create");

    let wrong_state = PersonalStateV2::empty("dataset-test".to_owned()).expect("wrong state");
    assert!(
        snapshot
            .mark_active(&fixture.checkpoint, &wrong_state)
            .is_err()
    );
    let mut wrong_checkpoint = fixture.checkpoint.clone();
    wrong_checkpoint.payload.checkpoint_sequence += 1;
    assert!(
        snapshot
            .mark_active(&wrong_checkpoint, &fixture.state)
            .is_err()
    );
    assert_eq!(snapshot.enrollment(), EnrollmentState::PendingLedgerCommit);
    snapshot
        .mark_active(&fixture.checkpoint, &fixture.state)
        .expect("activate");
    store.save(&mut snapshot).expect("save exact activation");
    snapshot
        .advance_checkpoint(7, "c".repeat(SHA256_HEX_BYTES))
        .expect("checkpoint");
    store.save(&mut snapshot).expect("save active");

    assert_eq!(snapshot.revision(), 3);
    assert_eq!(snapshot.checkpoint_sequence(), Some(7));
    assert_eq!(
        snapshot.advance_checkpoint(6, "d".repeat(SHA256_HEX_BYTES)),
        Err(VaultError::RevisionConflict)
    );
    snapshot.mark_revoked().expect("revoke");
    store.save(&mut snapshot).expect("save revoked");
    assert_eq!(
        store.load().expect("load revoked").enrollment(),
        EnrollmentState::Revoked
    );
}

#[test]
fn join_activation_rejects_missing_remote_state_and_unexplained_causal_coverage() {
    let mut fixture = pending_ledger_fixture();
    let mut library = crate::library::Library::default();
    library.toggle_favorite(&crate::api::Song::remote(
        "local-favorite".to_owned(),
        "Local favorite".to_owned(),
        "Local artist".to_owned(),
        "3:00".to_owned(),
    ));
    let local = legacy_state(
        &library,
        &crate::playlists::Playlists::default(),
        &crate::signals::Signals::default(),
        &crate::station::StationStore::default(),
    )
    .expect("local state");
    let local_device_id = DeviceId::new(fixture.snapshot.device_id()).expect("local device id");
    let plan = plan_join_import(&fixture.state, &local, &local_device_id).expect("join preview");

    let mut replaced_remote_operation = plan.candidate.clone();
    replaced_remote_operation.operations[0].operation_id = "forged-initial-device".to_owned();
    replaced_remote_operation
        .normalize()
        .expect("structurally valid replacement");
    assert_eq!(
        fixture
            .snapshot
            .mark_active_after_join(&fixture.checkpoint, &replaced_remote_operation,),
        Err(VaultError::InvalidPrivateStore)
    );

    let mut fixture = pending_ledger_fixture();
    let local_device_id = DeviceId::new(fixture.snapshot.device_id()).expect("local device id");
    let mut unexplained = plan_join_import(&fixture.state, &local, &local_device_id)
        .expect("join preview")
        .candidate;
    unexplained.version_vector.0.insert(
        DeviceId::new("foreign-causal-source").expect("foreign id"),
        1,
    );
    unexplained
        .validate()
        .expect("high-water coverage is structurally valid");
    assert_eq!(
        fixture
            .snapshot
            .mark_active_after_join(&fixture.checkpoint, &unexplained),
        Err(VaultError::InvalidPrivateStore)
    );
}

#[test]
fn join_activation_authenticates_the_exact_pending_checkpoint() {
    let mut fixture = pending_ledger_fixture();
    let mut tampered_checkpoint = fixture.checkpoint.clone();
    let replacement = if tampered_checkpoint.signature.starts_with('A') {
        "B"
    } else {
        "A"
    };
    tampered_checkpoint
        .signature
        .replace_range(0..1, replacement);
    assert_eq!(
        fixture
            .snapshot
            .mark_active_after_join(&tampered_checkpoint, &fixture.state),
        Err(VaultError::SignatureVerificationFailed)
    );

    let fixture = pending_ledger_fixture();
    let expected_hash = fixture.checkpoint.hash().expect("approved hash");
    let mut snapshot = fixture.snapshot;
    snapshot
        .mark_active_after_join(&fixture.checkpoint, &fixture.state)
        .expect("no-op join activation");
    assert_eq!(snapshot.checkpoint_hash(), Some(expected_hash.as_str()));
}

#[cfg(unix)]
#[test]
fn weak_permissions_are_rejected_without_repair() {
    use std::os::unix::fs::PermissionsExt;

    let directory = TestDirectory::new();
    let store = directory.store();
    let mut snapshot = pending_ledger_snapshot();
    store.create(&mut snapshot).expect("create");
    fs::set_permissions(directory.path(), fs::Permissions::from_mode(0o644))
        .expect("weaken permissions");

    assert_eq!(store.load().err(), Some(VaultError::InvalidPrivateStore));
    assert_eq!(
        fs::metadata(directory.path())
            .expect("metadata")
            .permissions()
            .mode()
            & 0o7777,
        0o644
    );
}
