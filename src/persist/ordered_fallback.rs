use super::*;

#[derive(Debug)]
pub struct PersistenceFallbackError {
    failures: Vec<(StoreKind, String)>,
}

impl PersistenceFallbackError {
    pub fn failures(&self) -> impl Iterator<Item = (StoreKind, &str)> {
        self.failures
            .iter()
            .map(|(store, error)| (*store, error.as_str()))
    }
}

impl std::fmt::Display for PersistenceFallbackError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            formatter,
            "{} persistence fallback(s) failed",
            self.failures.len()
        )?;
        for (store, error) in &self.failures {
            write!(formatter, "; {}: {error}", store.label())?;
        }
        Ok(())
    }
}

impl std::error::Error for PersistenceFallbackError {}

impl PersistHandle {
    /// Retries all panic-frontier operations concurrently; failed writes stay owned for recovery.
    pub async fn fallback_newest_owned(&self) -> Result<(), PersistenceFallbackError> {
        ensure_persistence_writes_allowed().map_err(|error| PersistenceFallbackError {
            failures: vec![(StoreKind::Config, error.to_string())],
        })?;
        let operations: Vec<_> = self.panic_shadow.snapshot().into_iter().flatten().collect();
        let writes = operations.into_iter().map(|operation| async move {
            let kind = operation.kind();
            let order = operation.order();
            let result = crate::util::blocking::spawn_io(move || operation.write()).await;
            let result = match result {
                Ok(result) => result,
                Err(error) => Err(std::io::Error::other(format!(
                    "ordered persistence fallback task failed: {error}"
                ))),
            };
            (kind, order, result)
        });

        let mut failures = Vec::new();
        for (kind, order, result) in futures::future::join_all(writes).await {
            match result {
                Ok(()) => {
                    let mut pending = lock(&self.pending);
                    if pending
                        .get(&kind)
                        .is_some_and(|current| current.order == order)
                    {
                        pending.remove(&kind);
                    }
                    drop(pending);
                    remove_inflight_if_order(&self.inflight, kind, order);
                    self.panic_shadow.clear_through(kind, order);
                }
                Err(error) => {
                    failures.push((kind, error.to_string()));
                    self.dirty.notify_one();
                }
            }
        }
        if failures.is_empty() {
            Ok(())
        } else {
            Err(PersistenceFallbackError { failures })
        }
    }

    /// Shutdown escape hatch: publishes under a new journal order before blocking I/O so older actor
    /// writes become no-ops. `Ok` means written or durably superseded; `Err` keeps ownership for recovery.
    pub async fn save_ordered_fallback(&self, snapshot: Snapshot) -> std::io::Result<()> {
        ensure_persistence_writes_allowed()?;
        let operation = PendingOperation::save(snapshot, self.order_source.accept());
        let kind = operation.kind();
        let order = operation.order;
        let operation = publish_pending_operation(&self.panic_shadow, operation).map_err(
            |PanicShadowSealed| {
                std::io::Error::new(
                    std::io::ErrorKind::WouldBlock,
                    "panic-time persistence frontier is sealed",
                )
            },
        )?;
        let prepared = match operation.panic_operation() {
            Ok(prepared) => prepared,
            Err(error) => {
                self.retain_ordered_operation(operation);
                return Err(error);
            }
        };
        match self
            .panic_shadow
            .publish(PanicOwnedOperation::Prepared(Arc::new(prepared.clone())))
        {
            Ok(()) => {}
            Err(PanicShadowSealed) => {
                // Pending form won publication before the seal; continue this admitted write.
            }
        }

        {
            let mut pending = lock(&self.pending);
            if pending
                .get(&kind)
                .is_some_and(|current| current.order > order)
            {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::WouldBlock,
                    "ordered persistence fallback was superseded before admission",
                ));
            }
            pending.insert_owned(operation);
        }

        if !retain_newest_inflight(&self.inflight, prepared.clone()) {
            let mut pending = lock(&self.pending);
            if pending
                .get(&kind)
                .is_some_and(|current| current.order == order)
            {
                pending.remove(&kind);
            }
            return Err(std::io::Error::new(
                std::io::ErrorKind::WouldBlock,
                "ordered persistence fallback was superseded during admission",
            ));
        }
        self.dirty.notify_one();

        let result =
            crate::util::blocking::spawn_io(move || write_panic_operation(&prepared)).await;
        match result {
            Ok(Ok(())) => {
                let mut pending = lock(&self.pending);
                if pending
                    .get(&kind)
                    .is_some_and(|current| current.order == order)
                {
                    pending.remove(&kind);
                }
                drop(pending);
                remove_inflight_if_order(&self.inflight, kind, order);
                self.panic_shadow.clear_through(kind, order);
                Ok(())
            }
            Ok(Err(error)) => {
                self.dirty.notify_one();
                Err(error)
            }
            Err(error) => {
                self.dirty.notify_one();
                Err(std::io::Error::other(format!(
                    "ordered persistence fallback task failed: {error}"
                )))
            }
        }
    }

    fn retain_ordered_operation(&self, operation: ShadowCoveredOperation) {
        let kind = operation.kind();
        let order = operation.order;
        let mut pending = lock(&self.pending);
        if pending
            .get(&kind)
            .is_none_or(|current| current.order <= order)
        {
            pending.insert_owned(operation);
        }
        drop(pending);
        self.dirty.notify_one();
    }
}
