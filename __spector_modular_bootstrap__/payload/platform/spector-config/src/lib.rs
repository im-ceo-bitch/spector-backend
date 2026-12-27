//! Strict startup configuration and tenant-bound integration credentials.
use serde::Deserialize;
use sha2::{Digest, Sha256};
use spector_core::{DomainError, Principal, RuntimeMode, Scope, TenantId};
use std::{
    collections::HashSet, env, fs::File, io::Read, net::SocketAddr, path::Path, time::Duration,
};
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

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DigestInput {
    tenant_id: Uuid,
    token_sha256: String,
    scope: Scope,
}

const MAX_REGISTRY_BYTES: usize = 128 * 1024;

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
        if input.len() > MAX_REGISTRY_BYTES {
            return Err(ConfigError::Invalid("credential registry size"));
        }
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

    /// Server-side registry containing only digests of independent high-entropy
    /// bearer tokens. The digest itself is never accepted as authentication.
    pub fn from_digest_json(input: &str) -> Result<Self, ConfigError> {
        let invalid = || ConfigError::Invalid("SPECTOR_API_KEYS_FILE");
        if input.len() > MAX_REGISTRY_BYTES {
            return Err(invalid());
        }
        let values: Vec<DigestInput> = serde_json::from_str(input).map_err(|_| invalid())?;
        if values.is_empty() || values.len() > 256 {
            return Err(invalid());
        }
        let mut seen = HashSet::new();
        let mut entries = Vec::with_capacity(values.len());
        for entry in values {
            let bytes = entry.token_sha256.as_bytes();
            if bytes.len() != 64
                || !bytes
                    .iter()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(b))
            {
                return Err(invalid());
            }
            let mut digest = [0_u8; 32];
            for (i, value) in digest.iter_mut().enumerate() {
                let octet = &entry.token_sha256[2 * i..2 * i + 2];
                *value = u8::from_str_radix(octet, 16).map_err(|_| invalid())?;
            }
            if !seen.insert(digest) {
                return Err(invalid());
            }
            entries.push(Credential {
                principal: Principal {
                    tenant: TenantId::new(entry.tenant_id).map_err(|_| invalid())?,
                    scope: entry.scope,
                },
                digest,
            });
        }
        Ok(Self { entries })
    }

    pub fn from_digest_file(path: &Path) -> Result<Self, ConfigError> {
        let invalid = || {
            ConfigError::Invalid(
                "SPECTOR_API_KEYS_FILE must be a private regular file containing digests",
            )
        };
        // Require a regular file, check the opened descriptor's metadata, and
        // read at most the permitted size. Deploy from a trusted private directory.
        let initial = std::fs::symlink_metadata(path).map_err(|_| invalid())?;
        if !initial.is_file() {
            return Err(invalid());
        }
        let file = File::open(path).map_err(|_| invalid())?;
        let metadata = file.metadata().map_err(|_| invalid())?;
        if !metadata.is_file() || metadata.len() > MAX_REGISTRY_BYTES as u64 {
            return Err(invalid());
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            if metadata.mode() & 0o077 != 0
                || metadata.ino() != initial.ino()
                || metadata.dev() != initial.dev()
            {
                return Err(invalid());
            }
        }
        let mut input = String::new();
        file.take(MAX_REGISTRY_BYTES as u64 + 1)
            .read_to_string(&mut input)
            .map_err(|_| invalid())?;
        Self::from_digest_json(&input)
    }

    fn from_env(mode: RuntimeMode) -> Result<Self, ConfigError> {
        let raw = env::var_os("SPECTOR_API_KEYS_JSON");
        let file = env::var_os("SPECTOR_API_KEYS_FILE");
        match (raw, file, mode) {
            (None, Some(file), _) => Self::from_digest_file(Path::new(&file)),
            (Some(raw), None, RuntimeMode::Sandbox) => Self::from_json(
                raw.to_str()
                    .ok_or(ConfigError::Invalid("SPECTOR_API_KEYS_JSON"))?,
            ),
            _ => Err(ConfigError::Invalid(
                "choose one credential source; production requires SPECTOR_API_KEYS_FILE",
            )),
        }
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
    pub cpu_workers: usize,
    pub observability_http_addr: Option<SocketAddr>,
    pub auth: AuthRegistry,
    pub allow_insecure_bind: bool,
}

impl Config {
    pub fn from_env(mode: RuntimeMode) -> Result<Self, ConfigError> {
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
        let observability_http_addr = match env::var("SPECTOR_OBSERVABILITY_HTTP_ADDR") {
            Ok(addr) => Some(
                addr.parse()
                    .map_err(|_| ConfigError::Invalid("SPECTOR_OBSERVABILITY_HTTP_ADDR"))?,
            ),
            Err(env::VarError::NotPresent) => None,
            Err(_) => return Err(ConfigError::Invalid("SPECTOR_OBSERVABILITY_HTTP_ADDR")),
        };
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
            cpu_workers: setting("SPECTOR_CPU_WORKERS", "2")?,
            observability_http_addr,
            auth: AuthRegistry::from_env(mode)?,
            allow_insecure_bind: setting("SPECTOR_ALLOW_INSECURE_BIND", "false")?,
        };
        config.validate()?;
        if mode == RuntimeMode::Production && config.allow_insecure_bind {
            return Err(ConfigError::Invalid(
                "production requires loopback listeners behind trusted TLS ingress",
            ));
        }
        Ok(config)
    }

    pub fn validate(&self) -> Result<(), ConfigError> {
        if !(1..=32).contains(&self.cpu_workers) {
            return Err(ConfigError::Invalid("SPECTOR_CPU_WORKERS"));
        }
        if self.observability_http_addr.is_some_and(|addr| {
            !addr.ip().is_loopback()
                || addr.port() == 0
                || addr == self.http_addr
                || addr == self.grpc_addr
        }) {
            return Err(ConfigError::Invalid(
                "SPECTOR_OBSERVABILITY_HTTP_ADDR must be a distinct loopback address",
            ));
        }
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
    fn digest_registry_never_authenticates_the_digest() {
        let digest = format!("{:x}", Sha256::digest(TOKEN.as_bytes()));
        let v = json!({"tenant_id":Uuid::new_v4(),"token_sha256":digest,"scope":"read_only"});
        let auth = AuthRegistry::from_digest_json(&json!([v.clone()]).to_string()).unwrap();
        assert!(auth.authenticate(Some(&format!("Bearer {TOKEN}"))).is_ok());
        assert!(auth
            .authenticate(Some(&format!("Bearer {digest}")))
            .is_err());
        assert!(AuthRegistry::from_digest_json(&json!([v.clone(), v]).to_string()).is_err());
        assert!(AuthRegistry::from_digest_json(
            &json!([{"tenant_id":Uuid::new_v4(),"token_sha256":"bad","scope":"read_write"}])
                .to_string()
        )
        .is_err());
    }

    #[test]
    fn rejects_duplicate_and_missing_keys() {
        let v = json!({"tenant_id":Uuid::new_v4(),"token":TOKEN,"scope":"read_write"});
        assert!(AuthRegistry::from_json(&json!([v.clone(), v]).to_string()).is_err());
        assert!(AuthRegistry::from_json("[]").is_err());
    }
}
