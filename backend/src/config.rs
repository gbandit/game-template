use std::env;

/// What the platform tells the backend through its environment. A missing
/// variable panics at boot, so bad configuration shows up at once.
pub struct Config {
    pub auth_issuer: String,
    pub auth_audience: String,
    pub auth_jwks_url: String,
}

impl Config {
    pub fn from_env() -> Self {
        Self {
            auth_issuer: env::var("AUTH_ISSUER").expect("AUTH_ISSUER must be set"),
            auth_audience: env::var("AUTH_AUDIENCE").expect("AUTH_AUDIENCE must be set"),
            auth_jwks_url: env::var("AUTH_JWKS_URL").expect("AUTH_JWKS_URL must be set"),
        }
    }
}
