#[cfg(test)]
use super::automock;
use super::{
    CheckFailedSnafu, DrgModioError, Extensions, FetchDependenciesFailedSnafu, FetchModFailedSnafu,
    FetchModFileFailedSnafu, FetchModFilesFailedSnafu, GenericModioSnafu, HashMap, HashSet,
    MODIO_DRG_ID, Middleware, MissingOauthTokenSnafu, ModioMod, ModioModResponse, Next, Request,
    Response, info, modio, warn,
};
use super::{RetryPolicy, global_rate_gate};
use snafu::{OptionExt, ResultExt};

/// Ids sent in one mod.io `id-in` filter. The filter goes into the query string, and a
/// large profile's cache holds hundreds of mods: all of them in one URL fails with
/// HTTP 414 URI Too Long. 100 seven-digit ids keep the query under ~1 KB.
const MAX_IDS_PER_REQUEST: usize = 100;

#[derive(Default)]
struct LoggingMiddleware {
    requests: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    policy: RetryPolicy,
}

#[async_trait::async_trait]
impl Middleware for LoggingMiddleware {
    async fn handle(
        &self,
        req: Request,
        extensions: &mut Extensions,
        next: Next<'_>,
    ) -> reqwest_middleware::Result<Response> {
        let mut retries = 0_u32;
        loop {
            global_rate_gate().wait().await;
            info!(
                "request started {} {:?}",
                self.requests
                    .fetch_add(1, std::sync::atomic::Ordering::Relaxed),
                req.url().path()
            );
            let res = next.clone().run(req.try_clone().unwrap(), extensions).await;
            let retry_after = match &res {
                Ok(response)
                    if response.status() == reqwest::StatusCode::REQUEST_TIMEOUT
                        || response.status().as_u16() == 425
                        || response.status() == reqwest::StatusCode::TOO_MANY_REQUESTS
                        || response.status().is_server_error() =>
                {
                    response
                        .headers()
                        .get(reqwest::header::RETRY_AFTER)
                        .and_then(|value| value.to_str().ok())
                        .and_then(|value| value.parse::<u64>().ok())
                }
                Err(reqwest_middleware::Error::Reqwest(error))
                    if crate::providers::is_transport_error(error) =>
                {
                    // A disconnected client must not sit through the HTTP status
                    // retry backoff. The next explicit action can retry normally.
                    warn!("mod.io transport failure at {}: {error}", req.url().path());
                    return res;
                }
                _ => return normalize_response(res).await,
            };
            let next_retry = retries.saturating_add(1);
            // 429 responses gate *all* mod.io client instances, including when
            // this request has exhausted its own retry budget.
            let rate_limited = res
                .as_ref()
                .is_ok_and(|response| response.status() == reqwest::StatusCode::TOO_MANY_REQUESTS);
            let delay = self.policy.delay(next_retry, retry_after);
            if rate_limited {
                global_rate_gate().defer(delay);
            }
            if retries >= self.policy.max_retries {
                warn!(
                    "mod.io request {}: exhausted {} retries",
                    req.url().path(),
                    retries
                );
                return normalize_response(res).await;
            }
            retries = next_retry;
            warn!(
                "mod.io request {}: retry {retries} in {}s",
                req.url().path(),
                delay.as_secs_f64()
            );
            if !rate_limited {
                tokio::time::sleep(delay).await;
            }
        }
    }
}

/// Turns responses that are not JSON into a mod.io-style JSON error.
///
/// The `modio` client decodes every body as JSON, so an empty body, a
/// Cloudflare/maintenance HTML page or a captive-portal page used to surface
/// as the useless `error decoding response body: expected value at line 1
/// column 1`. Here such a response gets a JSON error body that carries the
/// HTTP status, the content type and the start of the original body. The
/// status code and headers (rate limit, `Retry-After`) are kept; a 2xx with an
/// unusable body becomes a 502 so it is reported as an error.
async fn normalize_response(
    res: reqwest_middleware::Result<Response>,
) -> reqwest_middleware::Result<Response> {
    use reqwest::header::{CONTENT_ENCODING, CONTENT_LENGTH, CONTENT_TYPE};

    let Ok(response) = res else { return res };
    let status = response.status();
    let content_type = response
        .headers()
        .get(CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let is_json = content_type.contains("json");
    let inspect = if status.is_success() {
        status != reqwest::StatusCode::NO_CONTENT
            && (content_type.starts_with("text/") || response.content_length() == Some(0))
    } else {
        !is_json
    };
    if !inspect {
        return Ok(response);
    }

    let version = response.version();
    let mut headers = response.headers().clone();
    let path = response.url().path().to_owned();
    let body = match response.bytes().await {
        Ok(body) => body,
        Err(error) => return Err(reqwest_middleware::Error::Reqwest(error)),
    };
    let rebuild = |status, headers, body: bytes::Bytes| {
        let mut builder = http::Response::builder().status(status).version(version);
        if let Some(map) = builder.headers_mut() {
            *map = headers;
        }
        builder
            .body(body)
            .map(Response::from)
            .expect("valid response parts")
    };

    if serde_json::from_slice::<serde_json::Value>(&body).is_ok() {
        return Ok(rebuild(status, headers, body));
    }

    let snippet: String = String::from_utf8_lossy(&body)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(200)
        .collect();
    let snippet = if snippet.is_empty() {
        "empty body".to_owned()
    } else {
        snippet
    };
    let error_status = if status.is_success() {
        reqwest::StatusCode::BAD_GATEWAY
    } else {
        status
    };
    let message = format!(
        "mod.io returned a non-JSON response (HTTP {}, content-type {:?}): {snippet}",
        status.as_u16(),
        content_type,
    );
    warn!("mod.io request {path}: {message}");
    let json = serde_json::json!({
        "error": {
            "code": error_status.as_u16(),
            "error_ref": 0,
            "message": message,
        }
    });
    headers.remove(CONTENT_LENGTH);
    headers.remove(CONTENT_ENCODING);
    headers.insert(
        CONTENT_TYPE,
        reqwest::header::HeaderValue::from_static("application/json"),
    );
    Ok(rebuild(error_status, headers, json.to_string().into()))
}

#[cfg_attr(test, automock)]
#[async_trait::async_trait]
pub trait DrgModio: Sync + Send {
    fn with_parameters(parameters: &HashMap<String, String>) -> Result<Self, DrgModioError>
    where
        Self: Sized;
    async fn check(&self) -> Result<(), DrgModioError>;
    async fn fetch_mod(&self, url: String, id: u32) -> Result<ModioMod, DrgModioError>;
    async fn fetch_files(&self, url: String, mod_id: u32) -> Result<ModioMod, DrgModioError>;
    async fn fetch_file(
        &self,
        url: String,
        mod_id: u32,
        modfile_id: u32,
    ) -> Result<modio::files::File, DrgModioError>;
    async fn fetch_dependencies(&self, url: String, mod_id: u32)
    -> Result<Vec<u32>, DrgModioError>;
    async fn fetch_mods_by_name(
        &self,
        name_id: &str,
    ) -> Result<Vec<ModioModResponse>, DrgModioError>;
    async fn fetch_mods_by_ids(
        &self,
        filter_ids: Vec<u32>,
    ) -> Result<Vec<modio::mods::Mod>, DrgModioError>;
    async fn fetch_mod_updates_since(
        &self,
        mod_ids: Vec<u32>,
        last_update: u64,
    ) -> Result<HashSet<u32>, DrgModioError>;
    fn download<A: 'static>(&self, action: A) -> modio::download::Downloader
    where
        modio::download::DownloadAction: From<A>;
}

#[async_trait::async_trait]
impl DrgModio for modio::Modio {
    fn with_parameters(parameters: &HashMap<String, String>) -> Result<Self, DrgModioError> {
        let http = reqwest::Client::builder()
            .connect_timeout(std::time::Duration::from_secs(5))
            .build()
            .map_err(|source| DrgModioError::HttpClientInit { source })?;
        let client = reqwest_middleware::ClientBuilder::new(http)
            .with::<LoggingMiddleware>(Default::default())
            .build();
        let modio = modio::Modio::new(
            modio::Credentials::with_token(
                "".to_owned(), // TODO patch modio to not use API key at all
                parameters.get("oauth").context(MissingOauthTokenSnafu)?,
            ),
            client,
        )
        .context(GenericModioSnafu)?;

        Ok(modio)
    }

    async fn check(&self) -> Result<(), DrgModioError> {
        use modio::filter::Eq;
        use modio::mods::filters::Id;

        self.game(MODIO_DRG_ID)
            .mods()
            .search(Id::eq(0))
            .collect()
            .await
            .context(CheckFailedSnafu)?;
        Ok(())
    }

    async fn fetch_mod(&self, url: String, id: u32) -> Result<ModioMod, DrgModioError> {
        use modio::filter::{In, NotEq};
        use modio::mods::filters::Id;

        let files = self
            .game(MODIO_DRG_ID)
            .mod_(id)
            .files()
            .search(Id::ne(0))
            .collect()
            .await
            .with_context(|_| FetchModFilesFailedSnafu {
                mod_id: id,
                url: url.clone(),
            })?;

        let mods = self
            .game(MODIO_DRG_ID)
            .mods()
            .search(Id::_in(vec![id]))
            .collect()
            .await
            .context(FetchModFailedSnafu { mod_id: id, url })?;

        let r#mod = mods.into_iter().next().ok_or(DrgModioError::GenericError {
            msg: "mod.io returned no mod for the requested ID",
        })?;

        Ok(ModioMod::new(r#mod, files))
    }

    async fn fetch_files(&self, url: String, mod_id: u32) -> Result<ModioMod, DrgModioError> {
        use modio::filter::{In, NotEq};
        use modio::mods::filters::Id;

        let files = self
            .game(MODIO_DRG_ID)
            .mod_(mod_id)
            .files()
            .search(Id::ne(0))
            .collect()
            .await
            .with_context(|_| FetchModFilesFailedSnafu {
                mod_id,
                url: url.clone(),
            })?;

        let mods = self
            .game(MODIO_DRG_ID)
            .mods()
            .search(Id::_in(vec![mod_id]))
            .collect()
            .await
            .context(FetchModFailedSnafu { mod_id, url })?;

        let r#mod = mods.into_iter().next().ok_or(DrgModioError::GenericError {
            msg: "mod.io returned no mod for the requested ID",
        })?;

        Ok(ModioMod::new(r#mod, files))
    }

    async fn fetch_file(
        &self,
        url: String,
        mod_id: u32,
        modfile_id: u32,
    ) -> Result<modio::files::File, DrgModioError> {
        use modio::files::filters::Id;
        use modio::filter::Eq;

        let files = self
            .game(MODIO_DRG_ID)
            .mod_(mod_id)
            .files()
            .search(Id::eq(modfile_id))
            .collect()
            .await
            .with_context(|_| FetchModFileFailedSnafu {
                url: url.clone(),
                mod_id,
                modfile_id,
            })?;

        files
            .into_iter()
            .find(|file| file.id == modfile_id)
            .ok_or(DrgModioError::ModFileNotFound {
                url,
                mod_id,
                modfile_id,
            })
    }

    async fn fetch_dependencies(
        &self,
        url: String,
        mod_id: u32,
    ) -> Result<Vec<u32>, DrgModioError> {
        Ok(self
            .game(MODIO_DRG_ID)
            .mod_(mod_id)
            .dependencies()
            .list()
            .await
            .with_context(|_| FetchDependenciesFailedSnafu { url, mod_id })?
            .into_iter()
            .map(|d| d.mod_id)
            .collect::<Vec<_>>())
    }

    async fn fetch_mods_by_name(
        &self,
        name_id: &str,
    ) -> Result<Vec<ModioModResponse>, DrgModioError> {
        use modio::filter::Eq;
        use modio::mods::filters::NameId;

        let filter = NameId::eq(name_id);
        Ok(self
            .game(MODIO_DRG_ID)
            .mods()
            .search(filter)
            .collect()
            .await
            .context(GenericModioSnafu)?
            .into_iter()
            .map(|m| m.into())
            .collect())
    }

    async fn fetch_mods_by_ids(
        &self,
        filter_ids: Vec<u32>,
    ) -> Result<Vec<modio::mods::Mod>, DrgModioError> {
        use modio::filter::In;
        use modio::mods::filters::Id;

        let mut mods = Vec::with_capacity(filter_ids.len());
        for batch in filter_ids.chunks(MAX_IDS_PER_REQUEST) {
            mods.extend(
                self.game(MODIO_DRG_ID)
                    .mods()
                    .search(Id::_in(batch.to_vec()))
                    .collect()
                    .await
                    .context(GenericModioSnafu)?,
            );
        }
        Ok(mods)
    }

    async fn fetch_mod_updates_since(
        &self,
        mod_ids: Vec<u32>,
        last_update: u64,
    ) -> Result<HashSet<u32>, DrgModioError> {
        use modio::filter::Cmp;
        use modio::filter::In;
        use modio::filter::NotIn;

        use modio::mods::EventType as EventTypes;
        use modio::mods::filters::DateAdded;
        use modio::mods::filters::events::EventType;
        use modio::mods::filters::events::ModId;

        let mut updated = HashSet::new();
        for batch in mod_ids.chunks(MAX_IDS_PER_REQUEST) {
            let events = self
                .game(MODIO_DRG_ID)
                .mods()
                .events(
                    EventType::not_in(vec![
                        EventTypes::ModCommentAdded,
                        EventTypes::ModCommentDeleted,
                    ])
                    .and(ModId::_in(batch.to_vec()))
                    .and(DateAdded::gt(last_update)),
                )
                .collect()
                .await
                .context(GenericModioSnafu)?;
            updated.extend(events.iter().map(|e| e.mod_id));
        }
        Ok(updated)
    }

    fn download<A>(&self, action: A) -> modio::download::Downloader
    where
        modio::download::DownloadAction: From<A>,
    {
        self.download(action)
    }
}

#[cfg(test)]
mod http_tests {
    use super::*;
    use std::sync::Arc;
    use std::time::Duration;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    #[tokio::test]
    async fn expired_token_classification_uses_api_error_reference() {
        use crate::providers::ProviderError;

        for (status, error_ref, expected) in [
            (401, 11005, true),
            (401, 11002, false),
            (403, 11004, false),
            (404, 15000, false),
            (429, 11008, false),
        ] {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let host = format!("http://{}", listener.local_addr().unwrap());
            let server = tokio::spawn(async move {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut request = [0_u8; 2048];
                let _ = socket.read(&mut request).await.unwrap();
                let body = format!(
                    r#"{{"error":{{"code":{status},"error_ref":{error_ref},"message":"test error"}}}}"#
                );
                let response = format!(
                    "HTTP/1.1 {status} Error\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                socket.write_all(response.as_bytes()).await.unwrap();
            });
            let client = modio::Modio::host(
                host,
                modio::Credentials::with_token("".to_owned(), "test-token"),
                reqwest_middleware::ClientBuilder::new(reqwest::Client::new()).build(),
            )
            .unwrap();
            let error: ProviderError =
                tokio::time::timeout(Duration::from_secs(5), DrgModio::check(&client))
                    .await
                    .unwrap()
                    .unwrap_err()
                    .into();
            assert_eq!(error.network_failure_message(), None);
            assert_eq!(
                error.is_expired_modio_token(),
                expected,
                "error ref {error_ref}"
            );
            assert_eq!(
                error.is_rejected_modio_token(),
                status == 401,
                "status {status}, error ref {error_ref}"
            );
            assert!(!crate::providers::modio::is_unavailable_error(&error));
            let ProviderError::DrgModioError {
                source: DrgModioError::CheckFailed { source },
            } = error
            else {
                panic!("expected a failed mod.io probe");
            };
            let fetch_error: ProviderError = DrgModioError::FetchModFailed {
                source,
                url: "https://mod.io/g/drg/m/test".into(),
                mod_id: 42,
            }
            .into();
            assert_eq!(fetch_error.is_expired_modio_token(), expected);
            assert_eq!(fetch_error.is_rejected_modio_token(), status == 401);
            assert_eq!(
                crate::providers::modio::is_unavailable_error(&fetch_error),
                status == 404
            );
            let ProviderError::DrgModioError {
                source: DrgModioError::FetchModFailed { source, .. },
            } = fetch_error
            else {
                panic!("expected a mod fetch error");
            };
            let download_error = ProviderError::ModCtxtModioError { source, mod_id: 42 };
            assert_eq!(download_error.is_expired_modio_token(), expected);
            assert_eq!(download_error.is_rejected_modio_token(), status == 401);
            server.await.unwrap();
        }
    }

    /// A large cache's ids are split across requests, so no URL hits HTTP 414.
    #[tokio::test]
    async fn id_filters_are_split_into_bounded_requests() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let host = format!("http://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async move {
            let mut request_lines = Vec::new();
            for _ in 0..6 {
                let (mut socket, _) =
                    tokio::time::timeout(Duration::from_secs(5), listener.accept())
                        .await
                        .expect("request timeout")
                        .unwrap();
                let mut request = vec![0_u8; 16 * 1024];
                let read = socket.read(&mut request).await.unwrap();
                let text = String::from_utf8_lossy(&request[..read]).to_string();
                request_lines.push(text.lines().next().unwrap_or_default().to_owned());
                let body = r#"{"data":[],"result_count":0,"result_offset":0,"result_limit":100,"result_total":0}"#;
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                socket.write_all(response.as_bytes()).await.unwrap();
            }
            request_lines
        });
        let client = modio::Modio::host(
            host,
            modio::Credentials::new("test-key"),
            reqwest_middleware::ClientBuilder::new(reqwest::Client::new()).build(),
        )
        .unwrap();
        let ids: Vec<u32> = (1_000_000..1_000_250).collect();
        let updated = DrgModio::fetch_mod_updates_since(&client, ids.clone(), 0)
            .await
            .unwrap();
        assert!(updated.is_empty());
        let mods = DrgModio::fetch_mods_by_ids(&client, ids).await.unwrap();
        assert!(mods.is_empty());

        let lines = server.await.unwrap();
        assert_eq!(lines.len(), 6, "250 ids are 3 requests per call: {lines:?}");
        for line in &lines {
            let ids_in_line = line
                .split(['?', '&', ' '])
                .find_map(|part| {
                    part.strip_prefix("mod_id-in=")
                        .or_else(|| part.strip_prefix("id-in="))
                })
                .map_or(0, |list| list.split("%2C").count());
            assert!(ids_in_line > 0, "no id filter in: {line}");
            assert!(
                ids_in_line <= MAX_IDS_PER_REQUEST,
                "too many ids in one request: {line}"
            );
            assert!(
                line.len() < 2_000,
                "request line too long: {} bytes",
                line.len()
            );
        }
    }

    // A local HTTP stub: no live mod.io network and no external mock crates.
    async fn server(
        statuses: Vec<u16>,
    ) -> (
        String,
        tokio::task::JoinHandle<()>,
        Arc<std::sync::atomic::AtomicUsize>,
    ) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = format!("http://{}/", listener.local_addr().unwrap());
        let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let recorded = calls.clone();
        let handle = tokio::spawn(async move {
            for status in statuses {
                let (mut socket, _) =
                    tokio::time::timeout(Duration::from_secs(5), listener.accept())
                        .await
                        .expect("request timeout")
                        .unwrap();
                let mut request = [0_u8; 2048];
                let _ = socket.read(&mut request).await.unwrap();
                recorded.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let reason = match status {
                    200 => "OK",
                    404 => "Not Found",
                    410 => "Gone",
                    429 => "Too Many Requests",
                    500 => "Internal Server Error",
                    _ => "Status",
                };
                let response = format!(
                    "HTTP/1.1 {status} {reason}\r\nContent-Length: 2\r\nConnection: close\r\nRetry-After: 0\r\n\r\nOK"
                );
                socket.write_all(response.as_bytes()).await.unwrap();
            }
        });
        (address, handle, calls)
    }

    fn test_client(max_retries: u32) -> reqwest_middleware::ClientWithMiddleware {
        let middleware = LoggingMiddleware {
            policy: RetryPolicy {
                max_retries,
                base_delay: Duration::ZERO,
            },
            ..Default::default()
        };
        reqwest_middleware::ClientBuilder::new(reqwest::Client::new())
            .with(middleware)
            .build()
    }

    #[tokio::test]
    async fn connection_failure_skips_retry_backoff_and_is_not_a_mod_error() {
        use crate::providers::ProviderError;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let host = format!("http://{}", listener.local_addr().unwrap());
        drop(listener);
        let http = reqwest::Client::builder()
            .no_proxy()
            .connect_timeout(Duration::from_secs(1))
            .build()
            .unwrap();
        let client = modio::Modio::host(
            host,
            modio::Credentials::with_token("".to_owned(), "test-token"),
            reqwest_middleware::ClientBuilder::new(http)
                .with::<LoggingMiddleware>(Default::default())
                .build(),
        )
        .unwrap();
        // The ordinary first retry delay is 2s; a connection refusal must
        // finish without waiting for it, even with the default retry policy.
        let error: ProviderError =
            tokio::time::timeout(Duration::from_millis(1500), DrgModio::check(&client))
                .await
                .expect("connection failure entered retry backoff")
                .unwrap_err()
                .into();
        assert_eq!(
            error.network_failure_message(),
            Some("Could not reach mod.io.")
        );
        assert!(!error.is_expired_modio_token());
        assert!(!crate::providers::modio::is_unavailable_error(&error));
    }

    #[tokio::test]
    async fn non_json_error_body_becomes_json_error_with_status() {
        let (url, server, _) = server(vec![403]).await;
        let response = test_client(0).get(&url).send().await.unwrap();
        assert_eq!(response.status(), reqwest::StatusCode::FORBIDDEN);
        let body: serde_json::Value = response.json().await.unwrap();
        assert_eq!(body["error"]["code"], 403);
        let message = body["error"]["message"].as_str().unwrap();
        assert!(message.contains("non-JSON") && message.contains("HTTP 403"));
        server.await.unwrap();
    }

    #[tokio::test]
    async fn html_success_body_becomes_bad_gateway_json_error() {
        let html = http::Response::builder()
            .status(200)
            .header("content-type", "text/html")
            .body("<html>  Just a moment... </html>")
            .map(Response::from)
            .unwrap();
        let response = normalize_response(Ok(html)).await.unwrap();
        assert_eq!(response.status(), reqwest::StatusCode::BAD_GATEWAY);
        let body: serde_json::Value = response.json().await.unwrap();
        assert!(
            body["error"]["message"]
                .as_str()
                .unwrap()
                .contains("<html> Just a moment... </html>")
        );
        let empty = http::Response::builder()
            .status(200)
            .body("")
            .map(Response::from)
            .unwrap();
        let response = normalize_response(Ok(empty)).await.unwrap();
        assert_eq!(response.status(), reqwest::StatusCode::BAD_GATEWAY);
        let json = http::Response::builder()
            .status(200)
            .header("content-type", "application/json")
            .body(r#"{"ok":true}"#)
            .map(Response::from)
            .unwrap();
        let response = normalize_response(Ok(json)).await.unwrap();
        assert_eq!(response.status(), reqwest::StatusCode::OK);
        assert_eq!(response.text().await.unwrap(), r#"{"ok":true}"#);
    }

    #[tokio::test]
    async fn response_429_retries_then_succeeds() {
        let (url, server, calls) = server(vec![429, 200]).await;
        let response = test_client(1).get(&url).send().await.unwrap();
        assert_eq!(response.status(), reqwest::StatusCode::OK);
        server.await.unwrap();
        assert_eq!(calls.load(std::sync::atomic::Ordering::Relaxed), 2);
    }

    #[tokio::test]
    async fn response_429_has_bounded_retries() {
        let (url, server, calls) = server(vec![429, 429, 429]).await;
        let response = test_client(2).get(&url).send().await.unwrap();
        assert_eq!(response.status(), reqwest::StatusCode::TOO_MANY_REQUESTS);
        server.await.unwrap();
        assert_eq!(calls.load(std::sync::atomic::Ordering::Relaxed), 3);
    }

    #[tokio::test]
    async fn missing_mod_404_is_never_retried() {
        let (url, server, calls) = server(vec![404]).await;
        let response = test_client(5).get(&url).send().await.unwrap();
        assert_eq!(response.status(), reqwest::StatusCode::NOT_FOUND);
        server.await.unwrap();
        assert_eq!(calls.load(std::sync::atomic::Ordering::Relaxed), 1);
    }

    #[tokio::test]
    async fn response_500_retries_and_recovers() {
        let (url, server, calls) = server(vec![500, 200]).await;
        let response = test_client(1).get(&url).send().await.unwrap();
        assert_eq!(response.status(), reqwest::StatusCode::OK);
        server.await.unwrap();
        assert_eq!(calls.load(std::sync::atomic::Ordering::Relaxed), 2);
    }

    #[tokio::test]
    async fn truncated_http_body_is_reported_as_error() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/", listener.local_addr().unwrap());
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut request = [0u8; 2048];
            let _ = socket.read(&mut request).await.unwrap();
            socket
                .write_all(
                    b"HTTP/1.1 200 OK\r\nContent-Length: 32\r\nConnection: close\r\n\r\nshort",
                )
                .await
                .unwrap();
        });
        let response = reqwest::Client::new().get(url).send().await.unwrap();
        assert!(
            response.bytes().await.is_err(),
            "short body must not be accepted"
        );
        server.await.unwrap();
    }
}
