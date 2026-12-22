//! Strict startup configuration and tenant-bound integration credentials.
use serde::Deserialize;
use sha2::{Digest, Sha256};
use spector_core::{DomainError, Principal, Scope, TenantId};
use std::{collections::HashSet, env, net::SocketAddr, time::Duration};
use subtle::ConstantTimeEq;
use thiserror::Error;
use uuid::Uuid;

#[derive(Debug, Error)]
pub enum ConfigError {
    #[error("missing required setting: {0}")]
    Missing(&'static str),
    #[error("invalid setting: {0}")]
    Invalid(&'static str),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CredentialInput {
    tenant_id: Uuid,
    token: String,
    scope: Scope,
}

#[derive(Clone)]
struct Credential {
    principal: Principal,
    digest: [u8; 32],
}

#[derive(Clone)]
pub struct AuthRegistry {
    entries: Vec<Credential>,
}

impl AuthRegistry {
    pub fn from_json(input: &str) -> Result<Self, ConfigError> {
        let values: Vec<CredentialInput> = serde_json::from_str(input)
            .map_err(|_| ConfigError::Invalid("SPECTOR_API_KEYS_JSON"))?;
        if values.is_empty() || values.len() > 256 {
            return Err(ConfigError::Invalid("SPECTOR_API_KEYS_JSON"));
        }
        let mut seen = HashSet::new();
        let mut entries = Vec::with_capacity(values.len());
        for value in values {
            if !Self::valid_token(&value.token) {
                return Err(ConfigError::Invalid("API token length or format"));
            }
            let digest: [u8; 32] = Sha256::digest(value.token.as_bytes()).into();
            if !seen.insert(digest) {
                return Err(ConfigError::Invalid("duplicate API credential"));
            }
            let tenant = TenantId::new(value.tenant_id)
                .map_err(|_| ConfigError::Invalid("tenant identifier"))?;
            entries.push(Credential {
                principal: Principal {
                    tenant,
                    scope: value.scope,
                },
                digest,
            });
        }
        Ok(Self { entries })
    }

    fn valid_token(token: &str) -> bool {
        (32..=128).contains(&token.len())
            && token
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    }

    pub fn authenticate(&self, authorization: Option<&str>) -> Result<Principal, DomainError> {
        let (scheme, token) = authorization
            .and_then(|s| s.split_once(' '))
            .ok_or(DomainError::Unauthenticated)?;
        if !scheme.eq_ignore_ascii_case("bearer") || !Self::valid_token(token) {
            return Err(DomainError::Unauthenticated);
        }
        let digest: [u8; 32] = Sha256::digest(token.as_bytes()).into();
        let mut matched = None;
        // No early exit; fixed-length digest comparison for every configured key.
        for entry in &self.entries {
            if bool::from(entry.digest.ct_eq(&digest)) {
                matched = Some(entry.principal);
            }
        }
        matched.ok_or(DomainError::Unauthenticated)
    }
}

pub struct Config {
    pub http_addr: SocketAddr,
    pub grpc_addr: SocketAddr,
    pub database_url: String,
    pub db_max_connections: u32,
    pub request_timeout: Duration,
    pub concurrency_limit: usize,
    pub shutdown_timeout: Duration,
    pub auth: AuthRegistry,
    pub allow_insecure_bind: bool,
}

impl Config {
    pub fn from_env() -> Result<Self, ConfigError> {
        fn required(key: &'static str) -> Result<String, ConfigError> {
            env::var(key).map_err(|_| ConfigError::Missing(key))
        }
        fn setting<T: std::str::FromStr>(
            key: &'static str,
            default: &str,
        ) -> Result<T, ConfigError> {
            env::var(key)
                .unwrap_or_else(|_| default.to_owned())
                .parse()
                .map_err(|_| ConfigError::Invalid(key))
        }
        let config = Self {
            http_addr: setting("SPECTOR_HTTP_ADDR", "127.0.0.1:8080")?,
            grpc_addr: setting("SPECTOR_GRPC_ADDR", "127.0.0.1:50051")?,
            database_url: required("DATABASE_URL")?,
            db_max_connections: setting("SPECTOR_DB_MAX_CONNECTIONS", "16")?,
            request_timeout: Duration::from_secs(setting("SPECTOR_REQUEST_TIMEOUT_SECONDS", "10")?),
            concurrency_limit: setting("SPECTOR_CONCURRENCY_LIMIT", "128")?,
            shutdown_timeout: Duration::from_secs(setting(
                "SPECTOR_SHUTDOWN_TIMEOUT_SECONDS",
                "20",
            )?),
            auth: AuthRegistry::from_json(&required("SPECTOR_API_KEYS_JSON")?)?,
            allow_insecure_bind: setting("SPECTOR_ALLOW_INSECURE_BIND", "false")?,
        };
        config.validate()?;
        Ok(config)
    }

    pub fn validate(&self) -> Result<(), ConfigError> {
        if !(1..=512).contains(&self.db_max_connections) {
            return Err(ConfigError::Invalid("SPECTOR_DB_MAX_CONNECTIONS"));
        }
        if !(1..=4096).contains(&self.concurrency_limit) {
            return Err(ConfigError::Invalid("SPECTOR_CONCURRENCY_LIMIT"));
        }
        if !(1..=120).contains(&self.request_timeout.as_secs())
            || !(1..=120).contains(&self.shutdown_timeout.as_secs())
        {
            return Err(ConfigError::Invalid("request/shutdown timeout"));
        }
        if self.http_addr == self.grpc_addr
            || self.http_addr.port() == 0
            || self.grpc_addr.port() == 0
        {
            return Err(ConfigError::Invalid("listener addresses"));
        }
        if !self.allow_insecure_bind
            && (!self.http_addr.ip().is_loopback() || !self.grpc_addr.ip().is_loopback())
        {
            return Err(ConfigError::Invalid("public plaintext bind requires SPECTOR_ALLOW_INSECURE_BIND=true behind TLS termination"));
        }
        if !(self.database_url.starts_with("postgres://")
            || self.database_url.starts_with("postgresql://"))
        {
            return Err(ConfigError::Invalid("DATABASE_URL"));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    const TOKEN: &str = "Abcdef0123456789Abcdef0123456789___";

    #[test]
    fn binds_token_to_tenant_and_scope() {
        let tenant = Uuid::new_v4();
        let auth = AuthRegistry::from_json(
            &json!([{"tenant_id":tenant,"token":TOKEN,"scope":"read_only"}]).to_string(),
        )
        .unwrap();
        let p = auth.authenticate(Some(&format!("Bearer {TOKEN}"))).unwrap();
        assert_eq!(p.tenant.as_uuid(), tenant);
        assert!(p.require_write().is_err());
        assert!(auth.authenticate(Some("Bearer wrong")).is_err());
        assert!(auth.authenticate(None).is_err());
    }
    #[test]
    fn rejects_duplicate_and_missing_keys() {
        let v = json!({"tenant_id":Uuid::new_v4(),"token":TOKEN,"scope":"read_write"});
        assert!(AuthRegistry::from_json(&json!([v.clone(), v]).to_string()).is_err());
        assert!(AuthRegistry::from_json("[]").is_err());
    }
}
