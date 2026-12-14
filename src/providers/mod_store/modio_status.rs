// ModStore orchestration methods mechanically extracted; bodies unchanged.
use super::*;

impl ModStore {
    /// Status metadata is stored in cache.json, not in profiles or mod blobs.
    pub fn is_modio_unavailable(&self, spec: &ModSpecification) -> bool {
        crate::providers::modio::is_unavailable(&self.cache, &spec.url)
    }

    pub fn mark_modio_unavailable(&self, spec: &ModSpecification) {
        crate::providers::modio::mark_unavailable(&self.cache, &spec.url);
    }

    pub fn modio_retry_due(&self, spec: &ModSpecification) -> bool {
        crate::providers::modio::unavailable_retry_due(&self.cache, &spec.url)
    }

    pub fn clear_modio_unavailable(&self, spec: &ModSpecification) {
        crate::providers::modio::clear_unavailable(&self.cache, &spec.url);
    }

    pub(crate) fn has_cached_modio_metadata(&self, spec: &ModSpecification) -> bool {
        crate::providers::modio::has_cached_metadata(&spec.url, &self.cache)
    }

    pub(crate) fn awaiting_modio_metadata(&self, spec: &ModSpecification) -> bool {
        crate::providers::modio::is_valid_modio_url(&spec.url)
            && !self.is_modio_unavailable(spec)
            && !self.has_cached_modio_metadata(spec)
    }

    pub fn modio_cache_counts(&self) -> (usize, usize) {
        crate::providers::modio::cache_counts(&self.cache)
    }

    pub(crate) fn cached_modio_file(&self, spec: &ModSpecification) -> Option<(u32, u32)> {
        crate::providers::modio::cached_file(&spec.url, &self.cache)
    }

    pub(crate) fn cached_newest_modio_version(
        &self,
        id: u32,
        files: impl IntoIterator<Item = u32>,
    ) -> Option<u32> {
        crate::providers::modio::cached_newest_version(id, files, &self.cache)
    }

    pub(crate) fn cached_modio_version_label(&self, id: u32, file: u32) -> Option<String> {
        crate::providers::modio::cached_version_label(id, file, &self.cache)
    }

    pub(crate) fn cached_modio_name(&self, id: u32) -> Option<String> {
        crate::providers::modio::cached_name(id, &self.cache)
    }
}

impl ModStore {
    /// On-demand disk metadata check; do not call this from idle UI rendering.
    pub(crate) fn cached_modio_blob_hash(&self, spec: &ModSpecification) -> Option<String> {
        crate::providers::modio::cached_blob_hash(&spec.url, &self.cache, &self.blob_cache)
    }

    pub(crate) fn verify_cached_modio_blob(
        &self,
        spec: &ModSpecification,
        expected: Option<&str>,
    ) -> bool {
        crate::providers::modio::verify_cached_blob(
            &spec.url,
            &self.cache,
            &self.blob_cache,
            expected,
        )
    }

    pub(crate) fn has_cached_modio_download(&self, spec: &ModSpecification) -> bool {
        crate::providers::modio::has_cached_download(&spec.url, &self.cache, &self.blob_cache)
    }
}

impl ModStore {
    /// Acknowledgement is deliberately separate from actual upstream availability.
    /// This does no filesystem I/O; callers must also verify the cached download.
    pub(crate) fn is_kept_modio_version(&self, spec: &ModSpecification) -> bool {
        let Some(pair) = crate::providers::modio::pinned_file(&spec.url) else {
            return false;
        };
        self.cache
            .read()
            .unwrap()
            .get::<crate::providers::modio::ModioCache>("modio")
            .is_some_and(|cache| cache.kept_versions.contains(&pair))
    }

    /// Use the provider's canonical resolution, never guess a different version.
    pub(crate) fn keep_cached_spec(&self, spec: &ModSpecification) -> Option<ModSpecification> {
        if !self.is_modio_unavailable(spec) || !self.has_cached_modio_download(spec) {
            return None;
        }
        let pair = self.cached_modio_file(spec)?;
        let pinned = ModSpecification::new(self.get_mod_info(spec)?.resolution.url.0);
        if crate::providers::modio::pinned_file(&pinned.url) != Some(pair)
            || !self.has_cached_modio_download(&pinned)
        {
            return None;
        }
        Some(pinned)
    }

    pub(crate) fn set_kept_modio_version(
        &self,
        spec: &ModSpecification,
        keep: bool,
    ) -> Result<(), ProviderError> {
        let fail = |reason: String| ProviderError::CacheCleanupFailed { reason };
        let pair = crate::providers::modio::pinned_file(&spec.url).ok_or_else(|| {
            fail("Keeping a cached version requires an exact mod.io file ID".into())
        })?;
        if keep && (!self.is_modio_unavailable(spec) || !self.has_cached_modio_download(spec)) {
            return Err(fail(
                "The unavailable cached version is no longer available".into(),
            ));
        }
        let mut lock = self.cache.write().unwrap();
        let versions = &mut lock
            .get_mut::<crate::providers::modio::ModioCache>("modio")
            .kept_versions;
        let was_kept = versions.contains(&pair);
        if was_kept == keep {
            return Ok(());
        }
        if keep {
            versions.insert(pair);
        } else {
            versions.remove(&pair);
        }
        if let Err(error) = lock.save() {
            let versions = &mut lock
                .get_mut::<crate::providers::modio::ModioCache>("modio")
                .kept_versions;
            if was_kept {
                versions.insert(pair);
            } else {
                versions.remove(&pair);
            }
            return Err(fail(format!("Could not save kept cached version: {error}")));
        }
        Ok(())
    }
}
