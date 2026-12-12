use std::collections::HashMap;
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

use axum::extract::FromRequestParts;
use axum::http::header::AUTHORIZATION;
use axum::http::request::Parts;
use jsonwebtoken::{Algorithm, DecodingKey, Validation, decode, decode_header, jwk::JwkSet};
use serde::Deserialize;

use crate::AppState;
use crate::errors::AppError;

/// How often the signing keys are fetched again in the background, so a key
/// auth-service has stopped publishing stops being accepted.
const JWKS_REFRESH_INTERVAL: Duration = Duration::from_secs(300);
/// A token signed by a key the cache does not know fetches the keys at once,
/// so a rotated key works right away. No more often than this, so tokens with
/// made-up key ids cannot flood auth-service through the game.
const JWKS_REFETCH_MIN_INTERVAL: Duration = Duration::from_secs(10);
/// A fetch that hangs would otherwise hold every request waiting on it.
const JWKS_FETCH_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, Deserialize)]
pub struct AccessTokenClaims {
    pub sub: String,
    pub username: Option<String>,
    pub is_anon: bool,
}

#[derive(Clone)]
pub struct AuthVerifier {
    inner: Arc<Inner>,
}

struct Inner {
    validation: Validation,
    jwks_url: String,
    http: reqwest::Client,
    keys: RwLock<Keys>,
    /// When a fetch was last tried, whether it worked or not. Held while
    /// fetching, so requests that miss together fetch once.
    last_fetch: tokio::sync::Mutex<Instant>,
}

type Keys = HashMap<String, DecodingKey>;

impl AuthVerifier {
    pub async fn from_jwks_url(
        issuer: &str,
        audience: &str,
        jwks_url: String,
        http: reqwest::Client,
    ) -> Result<Self, String> {
        let mut validation = Validation::new(Algorithm::ES256);
        validation.set_issuer(&[issuer]);
        validation.set_audience(&[audience]);
        validation.required_spec_claims = ["sub", "exp", "iat", "aud", "iss"]
            .into_iter()
            .map(str::to_string)
            .collect();

        let keys = fetch_jwks_keys(&http, &jwks_url).await?;
        let verifier = Self {
            inner: Arc::new(Inner {
                validation,
                jwks_url,
                http,
                keys: RwLock::new(keys),
                last_fetch: tokio::sync::Mutex::new(Instant::now()),
            }),
        };

        let background = verifier.clone();
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(JWKS_REFRESH_INTERVAL).await;
                let mut last_fetch = background.inner.last_fetch.lock().await;
                if let Err(err) = background.refetch(&mut last_fetch).await {
                    tracing::warn!(error = %err, "failed to refresh auth jwks");
                }
            }
        });

        Ok(verifier)
    }

    pub async fn verify(&self, token: &str) -> Result<AccessTokenClaims, AppError> {
        let header = decode_header(token)
            .map_err(|err| AppError::Unauthorized(format!("invalid access token header: {err}")))?;
        let kid = header
            .kid
            .ok_or_else(|| AppError::Unauthorized("access token names no signing key".into()))?;

        if let Some(result) = self.decode_with(&kid, token) {
            return result;
        }
        let mut last_fetch = self.inner.last_fetch.lock().await;
        if last_fetch.elapsed() >= JWKS_REFETCH_MIN_INTERVAL {
            self.refetch(&mut last_fetch)
                .await
                .map_err(AppError::Internal)?;
        }
        drop(last_fetch);
        self.decode_with(&kid, token).unwrap_or_else(|| {
            Err(AppError::Unauthorized(format!(
                "access token is signed by unknown key {kid}"
            )))
        })
    }

    /// `None` when no key has this id.
    fn decode_with(&self, kid: &str, token: &str) -> Option<Result<AccessTokenClaims, AppError>> {
        let keys = self.keys();
        let key = keys.get(kid)?;
        Some(
            decode::<AccessTokenClaims>(token, key, &self.inner.validation)
                .map(|data| data.claims)
                .map_err(|err| AppError::Unauthorized(format!("invalid access token: {err}"))),
        )
    }

    fn keys(&self) -> std::sync::RwLockReadGuard<'_, Keys> {
        self.inner
            .keys
            .read()
            .expect("auth jwks cache lock poisoned")
    }

    /// Takes the held `last_fetch` lock and moves it on before fetching, so a
    /// failing auth-service is asked no more often than a working one.
    async fn refetch(&self, last_fetch: &mut Instant) -> Result<(), String> {
        *last_fetch = Instant::now();
        let keys = fetch_jwks_keys(&self.inner.http, &self.inner.jwks_url).await?;
        *self
            .inner
            .keys
            .write()
            .expect("auth jwks cache lock poisoned") = keys;
        Ok(())
    }
}

async fn fetch_jwks_keys(http: &reqwest::Client, jwks_url: &str) -> Result<Keys, String> {
    let jwks = http
        .get(jwks_url)
        .timeout(JWKS_FETCH_TIMEOUT)
        .send()
        .await
        .map_err(|err| format!("failed to fetch auth jwks from {jwks_url}: {err}"))?
        .error_for_status()
        .map_err(|err| format!("auth jwks endpoint returned error: {err}"))?
        .json::<JwkSet>()
        .await
        .map_err(|err| format!("failed to parse auth jwks: {err}"))?;

    let mut by_kid = HashMap::new();
    for jwk in &jwks.keys {
        let Some(kid) = jwk.common.key_id.clone() else {
            continue;
        };
        let decoding_key =
            DecodingKey::from_jwk(jwk).map_err(|err| format!("invalid jwk in auth jwks: {err}"))?;
        by_kid.insert(kid, decoding_key);
    }
    if by_kid.is_empty() {
        return Err("auth jwks did not contain any keys".into());
    }
    Ok(by_kid)
}

#[derive(Debug, Clone)]
pub struct AuthenticatedUser {
    pub claims: AccessTokenClaims,
}

impl AuthenticatedUser {
    pub fn id(&self) -> &str {
        &self.claims.sub
    }

    pub fn name(&self) -> &str {
        self.claims.username.as_deref().unwrap_or("Player")
    }

    pub fn is_anon(&self) -> bool {
        self.claims.is_anon
    }
}

impl FromRequestParts<AppState> for AuthenticatedUser {
    type Rejection = AppError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let auth_header = parts
            .headers
            .get(AUTHORIZATION)
            .and_then(|value| value.to_str().ok())
            .ok_or_else(|| AppError::Unauthorized("missing authorization header".into()))?;

        let token = auth_header
            .strip_prefix("Bearer ")
            .or_else(|| auth_header.strip_prefix("bearer "))
            .ok_or_else(|| {
                AppError::Unauthorized("authorization header must use bearer token".into())
            })?;

        let claims = state
            .auth_verifier
            .verify(token)
            .await?;

        Ok(Self { claims })
    }
}
