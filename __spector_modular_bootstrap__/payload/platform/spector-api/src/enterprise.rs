//! Operator-managed connectors and a separately authenticated pull/intake API.
use crate::{
    http::{credentials, ApiError},
    App,
};
use axum::{
    extract::{
        rejection::{JsonRejection, PathRejection, QueryRejection},
        Path, Query, Request, State,
    },
    http::{header, HeaderMap, HeaderValue, StatusCode},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use serde::Deserialize;
use spector_core::{DomainError, Principal};
use spector_enterprise::*;
use std::future::Future;
use uuid::Uuid;

#[derive(Debug)]
enum Error {
    Domain(DomainError),
    Enterprise(EnterpriseError),
    TooLarge,
}
impl From<DomainError> for Error {
    fn from(e: DomainError) -> Self {
        Self::Domain(e)
    }
}
impl From<EnterpriseError> for Error {
    fn from(e: EnterpriseError) -> Self {
        Self::Enterprise(e)
    }
}
impl IntoResponse for Error {
    fn into_response(self) -> Response {
        let (status, code, message) = match self {
            Self::Domain(e) => return ApiError(e).into_response(),
            Self::TooLarge => (
                StatusCode::PAYLOAD_TOO_LARGE,
                "payload_too_large",
                "enterprise request too large".into(),
            ),
            Self::Enterprise(EnterpriseError::Unauthenticated) => {
                return ApiError(DomainError::Unauthenticated).into_response()
            }
            Self::Enterprise(e) => {
                let (status, code) = match e {
                    EnterpriseError::Invalid(_) => (StatusCode::BAD_REQUEST, "invalid_request"),
                    EnterpriseError::Unauthenticated => unreachable!(),
                    EnterpriseError::Forbidden => (StatusCode::FORBIDDEN, "connector_forbidden"),
                    EnterpriseError::NotFound => (StatusCode::NOT_FOUND, "not_found"),
                    EnterpriseError::Conflict => (StatusCode::CONFLICT, "enterprise_conflict"),
                    EnterpriseError::Unavailable => {
                        (StatusCode::SERVICE_UNAVAILABLE, "enterprise_unavailable")
                    }
                    EnterpriseError::Internal => (StatusCode::INTERNAL_SERVER_ERROR, "internal"),
                };
                (status, code, e.to_string())
            }
        };
        (
            status,
            Json(serde_json::json!({"code":code,"message":message})),
        )
            .into_response()
    }
}
pub(crate) fn routes() -> Router<App> {
    Router::new()
        .route("/v1/enterprise/connectors", post(provision).get(list))
        .route("/v1/enterprise/connectors/{id}", get(detail))
        .route("/v1/enterprise/connectors/{id}/rotate", post(rotate))
        .route("/v1/enterprise/connectors/{id}/revoke", post(revoke))
        .route("/v1/enterprise/feed/pull", post(pull))
        .route("/v1/enterprise/feed/ack", post(ack))
        .route("/v1/enterprise/imports", post(import))
        .route("/v1/enterprise/imports/{external_id}", get(status))
        .route("/v1/enterprise/imports/{external_id}/cancel", post(cancel))
        .layer(middleware::from_fn(no_store))
}
async fn no_store(req: Request, next: Next) -> Response {
    let mut r = next.run(req).await;
    r.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, no-store"),
    );
    r
}
fn body<T>(v: Result<Json<T>, JsonRejection>) -> Result<T, Error> {
    match v {
        Ok(Json(v)) => Ok(v),
        Err(e) if e.status() == StatusCode::PAYLOAD_TOO_LARGE => Err(Error::TooLarge),
        _ => Err(DomainError::Invalid("invalid enterprise JSON").into()),
    }
}
fn path<T>(v: Result<Path<T>, PathRejection>) -> Result<T, Error> {
    Ok(
        v.map_err(|_| DomainError::Invalid("invalid enterprise path"))?
            .0,
    )
}
fn admin(app: &App, h: &HeaderMap, write: bool) -> Result<Principal, Error> {
    let p = app.authenticate(credentials(h))?;
    if write {
        p.require_write()?;
    }
    Ok(p)
}
fn key(h: &HeaderMap) -> Result<CredentialDigest, Error> {
    Ok(CredentialDigest::from_authorization(credentials(h))?)
}
fn store(app: &App) -> Result<&dyn EnterpriseStore, Error> {
    Ok(app.enterprise.as_deref().ok_or(DomainError::Unavailable)?)
}
async fn timed<T>(
    app: &App,
    f: impl Future<Output = Result<T, EnterpriseError>>,
) -> Result<T, Error> {
    let _permit = app
        .permits
        .clone()
        .try_acquire_owned()
        .map_err(|_| DomainError::Unavailable)?;
    Ok(tokio::time::timeout(app.timeout, f)
        .await
        .map_err(|_| DomainError::Unavailable)??)
}
fn created<T: serde::Serialize>(o: Outcome<T>) -> Response {
    (
        if o.replayed {
            StatusCode::OK
        } else {
            StatusCode::CREATED
        },
        Json(o),
    )
        .into_response()
}
async fn provision(
    State(app): State<App>,
    h: HeaderMap,
    v: Result<Json<ProvisionRequest>, JsonRejection>,
) -> Result<Response, Error> {
    let p = admin(&app, &h, true)?;
    Ok(created(
        timed(&app, store(&app)?.enterprise_provision(p.tenant, body(v)?)).await?,
    ))
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Page {
    after_id: Option<Uuid>,
    #[serde(default = "default_limit")]
    limit: u32,
}
fn default_limit() -> u32 {
    50
}
async fn list(
    State(app): State<App>,
    h: HeaderMap,
    q: Result<Query<Page>, QueryRejection>,
) -> Result<Json<ConnectorPage>, Error> {
    let p = admin(&app, &h, false)?;
    let q = q
        .map_err(|_| DomainError::Invalid("invalid enterprise page"))?
        .0;
    Ok(Json(
        timed(
            &app,
            store(&app)?.enterprise_connectors(p.tenant, q.after_id, q.limit),
        )
        .await?,
    ))
}
async fn detail(
    State(app): State<App>,
    h: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
) -> Result<Json<Connector>, Error> {
    let p = admin(&app, &h, false)?;
    Ok(Json(
        timed(&app, store(&app)?.enterprise_connector(p.tenant, path(id)?)).await?,
    ))
}
async fn rotate(
    State(app): State<App>,
    h: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
    v: Result<Json<RotateRequest>, JsonRejection>,
) -> Result<Json<Outcome<Connector>>, Error> {
    let p = admin(&app, &h, true)?;
    Ok(Json(
        timed(
            &app,
            store(&app)?.enterprise_rotate(p.tenant, path(id)?, body(v)?),
        )
        .await?,
    ))
}
async fn revoke(
    State(app): State<App>,
    h: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
    v: Result<Json<RevokeRequest>, JsonRejection>,
) -> Result<Json<Outcome<Connector>>, Error> {
    let p = admin(&app, &h, true)?;
    Ok(Json(
        timed(
            &app,
            store(&app)?.enterprise_revoke(p.tenant, path(id)?, body(v)?),
        )
        .await?,
    ))
}
async fn pull(
    State(app): State<App>,
    h: HeaderMap,
    v: Result<Json<PullRequest>, JsonRejection>,
) -> Result<Json<FeedBatch>, Error> {
    let k = key(&h)?;
    Ok(Json(
        timed(&app, store(&app)?.enterprise_pull(k, body(v)?)).await?,
    ))
}
async fn ack(
    State(app): State<App>,
    h: HeaderMap,
    v: Result<Json<AckRequest>, JsonRejection>,
) -> Result<Json<AckReceipt>, Error> {
    let k = key(&h)?;
    Ok(Json(
        timed(&app, store(&app)?.enterprise_ack(k, body(v)?)).await?,
    ))
}
async fn import(
    State(app): State<App>,
    h: HeaderMap,
    v: Result<Json<ImportRequest>, JsonRejection>,
) -> Result<Response, Error> {
    let k = key(&h)?;
    Ok(created(
        timed(&app, store(&app)?.enterprise_import(k, body(v)?)).await?,
    ))
}
async fn status(
    State(app): State<App>,
    h: HeaderMap,
    ext: Result<Path<String>, PathRejection>,
) -> Result<Json<ImportStatus>, Error> {
    let k = key(&h)?;
    Ok(Json(
        timed(&app, store(&app)?.enterprise_status(k, path(ext)?)).await?,
    ))
}
async fn cancel(
    State(app): State<App>,
    h: HeaderMap,
    ext: Result<Path<String>, PathRejection>,
    v: Result<Json<CancelRequest>, JsonRejection>,
) -> Result<Json<Outcome<ImportStatus>>, Error> {
    let k = key(&h)?;
    Ok(Json(
        timed(
            &app,
            store(&app)?.enterprise_cancel(k, path(ext)?, body(v)?),
        )
        .await?,
    ))
}
