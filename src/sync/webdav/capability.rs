use super::*;

/// Retry delays for Apache mod_dav, which weakens ETags during the 1s mtime window and omits ETag on PUT.
const WEAK_ETAG_READBACK_DELAYS: [Duration; 2] =
    [Duration::from_millis(400), Duration::from_millis(900)];

impl WebDavCapabilities {
    /// Allow headers vary across Nextcloud/Apache (MKCOL/PUT omitted on collections);
    /// probe_capabilities verifies methods directly against a marker object.
    pub fn supports_encrypted_sync(self) -> bool {
        self.dav_class_1 && self.options
    }
}

impl WebDavClient {
    /// 405 means the root already exists; 409 errors because the parent collection is missing.
    pub(super) async fn mkcol_root(
        &self,
        credential: &VaultCredential,
    ) -> Result<CollectionWriteResult, WebDavError> {
        let method = Method::from_bytes(b"MKCOL").map_err(|_| WebDavError::InvalidResponse)?;
        let request = self.authenticated_request(method, self.base.clone(), credential)?;
        let response = self.execute(request).await?;
        match response.status() {
            StatusCode::CREATED => Ok(CollectionWriteResult::Created),
            StatusCode::METHOD_NOT_ALLOWED => Ok(CollectionWriteResult::AlreadyPresent),
            _ => Err(status_error(&response)),
        }
    }

    pub(super) async fn get_readback(
        &self,
        key: &ObjectKey,
        credential: &VaultCredential,
        body_limit: usize,
        deadline: Option<VaultDeadline>,
    ) -> Result<Option<(EncryptedObject, ObjectMetadata)>, WebDavError> {
        for delay in WEAK_ETAG_READBACK_DELAYS {
            match self.get_inner(key, credential, body_limit, deadline).await {
                Err(WebDavError::MissingStrongEntityTag) => {
                    await_with_deadline(deadline, async move {
                        tokio::time::sleep(delay).await;
                        Ok(())
                    })
                    .await?;
                }
                result => return result,
            }
        }
        self.get_inner(key, credential, body_limit, deadline).await
    }
}
