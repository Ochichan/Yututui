use super::*;

/// Runs the inherited hook (media kill / terminal restore) before panic-time disk writes that may block on locks.
pub fn install_panic_flush(pending: PanicPending) {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        previous(info);
        match pending.shadow.seal_and_snapshot() {
            Ok(snapshot) => {
                for operation in snapshot.into_iter().flatten() {
                    let _ = operation.write();
                }
            }
            Err(PanicShadowSealed) => {
                // Another hook already owns the one-shot persistence frontier.
            }
        }
    }));
}
