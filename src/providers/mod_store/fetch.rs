// ModStore orchestration methods mechanically extracted; bodies unchanged.
use super::*;

impl ModStore {
    pub async fn fetch_mods(
        &self,
        mods: &[&ModResolution],
        update: bool,
        tx: Option<Sender<FetchProgress>>,
    ) -> Result<Vec<PathBuf>, ProviderError> {
        use futures::stream::{self, StreamExt, TryStreamExt};

        stream::iter(
            mods.iter()
                .map(|res| self.fetch_mod(res, update, tx.clone())),
        )
        .boxed() // without this the future becomes !Send https://github.com/rust-lang/rust/issues/104382
        .buffer_unordered(5)
        .try_collect::<Vec<_>>()
        .await
    }

    pub async fn fetch_mods_ordered(
        &self,
        mods: &[&ModResolution],
        update: bool,
        tx: Option<Sender<FetchProgress>>,
    ) -> Result<Vec<PathBuf>, ProviderError> {
        use futures::stream::{self, StreamExt, TryStreamExt};

        stream::iter(
            mods.iter()
                .map(|res| self.fetch_mod(res, update, tx.clone())),
        )
        .boxed() // without this the future becomes !Send https://github.com/rust-lang/rust/issues/104382
        .buffered(5)
        .try_collect::<Vec<_>>()
        .await
    }

    /// Retain the outcome of every requested download in input order. The
    /// existing five-request concurrency limit and provider retries still apply.
    pub(crate) async fn fetch_mods_ordered_results(
        &self,
        mods: &[&ModResolution],
        update: bool,
        tx: Option<Sender<FetchProgress>>,
    ) -> Vec<Result<PathBuf, ProviderError>> {
        use futures::stream::{self, StreamExt};
        stream::iter(
            mods.iter()
                .map(|res| self.fetch_mod(res, update, tx.clone())),
        )
        .boxed()
        .buffered(5)
        .collect::<Vec<_>>()
        .await
    }

    /// Explicit history recovery: no latest-version fallback, no availability
    /// override, and no replacement of the cached mapping on a hash mismatch.
    pub(crate) async fn recover_historical_mod(
        &self,
        spec: &ModSpecification,
        expected_hash: &str,
    ) -> Result<(), String> {
        if crate::providers::modio::pinned_file(&spec.url).is_none()
            || expected_hash.len() != 64
            || !expected_hash.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Err("Invalid historical file identity or SHA-256".into());
        }
        if self.verify_cached_modio_blob(spec, Some(expected_hash)) {
            return Ok(());
        }
        if self.is_modio_unavailable(spec) {
            return Err("Mod is unavailable; refresh its availability in Diagnostics first".into());
        }
        self.get_provider(&spec.url)
            .map_err(|error| error.to_string())?
            .recover_historical_mod(spec, expected_hash, self.cache.clone(), &self.blob_cache)
            .await?;
        if !self.verify_cached_modio_blob(spec, Some(expected_hash)) {
            return Err("Recovered file could not be verified".into());
        }
        self.save_cache_metadata()
            .map_err(|error| error.to_string())
    }

    pub async fn fetch_mod(
        &self,
        res: &ModResolution,
        update: bool,
        tx: Option<Sender<FetchProgress>>,
    ) -> Result<PathBuf, ProviderError> {
        self.get_provider(&res.url.0)?
            .fetch_mod(
                res,
                update,
                self.cache.clone(),
                &self.blob_cache.clone(),
                tx,
            )
            .await
    }
}
