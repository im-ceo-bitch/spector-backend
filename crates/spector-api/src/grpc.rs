use crate::{
    proto::{self, core_service_server::CoreService},
    App,
};
use spector_core::{DomainError, Event, EventQuery, NewEvent, Principal};
use tonic::{Request, Response, Status};

#[derive(Clone)]
pub struct GrpcCore {
    app: App,
}

impl GrpcCore {
    pub fn new(app: App) -> Self {
        Self { app }
    }

    pub fn service(self) -> proto::core_service_server::CoreServiceServer<Self> {
        proto::core_service_server::CoreServiceServer::new(self)
            .max_decoding_message_size(128 * 1024)
            .max_encoding_message_size(16 * 1024 * 1024)
    }

    #[allow(clippy::result_large_err)]
    fn principal<T>(&self, request: &Request<T>) -> Result<Principal, Status> {
        self.app
            .authenticate(
                request
                    .metadata()
                    .get("authorization")
                    .and_then(|v| v.to_str().ok()),
            )
            .map_err(status)
    }
}

#[allow(clippy::result_large_err)]
fn wire(event: Event) -> Result<proto::Event, Status> {
    Ok(proto::Event {
        tenant_id: event.tenant_id.as_uuid().to_string(),
        sequence: event.sequence,
        event_id: event.event_id.to_string(),
        occurred_at: event
            .occurred_at
            .format(&time::format_description::well_known::Rfc3339)
            .map_err(|_| Status::internal("timestamp serialization error"))?,
        kind: event.kind,
        idempotency_key: event.idempotency_key,
        payload_json: serde_json::to_string(&event.payload)
            .map_err(|_| Status::internal("serialization error"))?,
    })
}

fn status(error: DomainError) -> Status {
    let msg = error.to_string();
    match error {
        DomainError::Invalid(_) => Status::invalid_argument(msg),
        DomainError::Unauthenticated => Status::unauthenticated(msg),
        DomainError::Forbidden => Status::permission_denied(msg),
        DomainError::Conflict => Status::already_exists(msg),
        DomainError::Unavailable => Status::unavailable(msg),
        DomainError::Internal => Status::internal(msg),
    }
}

#[tonic::async_trait]
impl CoreService for GrpcCore {
    async fn get_info(
        &self,
        request: Request<proto::InfoRequest>,
    ) -> Result<Response<proto::InfoResponse>, Status> {
        self.principal(&request)?;
        let i = self.app.info();
        Ok(Response::new(proto::InfoResponse {
            name: i.name.into(),
            version: i.version.into(),
            api_version: i.api_version.into(),
            capabilities: i.capabilities.iter().map(|s| (*s).into()).collect(),
            runtime_mode: i.runtime_mode.as_str().into(),
        }))
    }

    async fn check_ready(
        &self,
        _request: Request<proto::ReadyRequest>,
    ) -> Result<Response<proto::ReadyResponse>, Status> {
        self.app.ready().await.map_err(status)?;
        Ok(Response::new(proto::ReadyResponse { ready: true }))
    }

    async fn append_event(
        &self,
        request: Request<proto::AppendEventRequest>,
    ) -> Result<Response<proto::AppendEventResponse>, Status> {
        let principal = self.principal(&request)?;
        let body = request.into_inner();
        let payload = serde_json::from_str(&body.payload_json)
            .map_err(|_| Status::invalid_argument("invalid JSON payload"))?;
        let outcome = self
            .app
            .append(
                principal,
                NewEvent {
                    kind: body.kind,
                    idempotency_key: body.idempotency_key,
                    payload,
                },
            )
            .await
            .map_err(status)?;
        Ok(Response::new(proto::AppendEventResponse {
            event: Some(wire(outcome.event)?),
            created: outcome.created,
        }))
    }

    async fn list_events(
        &self,
        request: Request<proto::ListEventsRequest>,
    ) -> Result<Response<proto::ListEventsResponse>, Status> {
        let principal = self.principal(&request)?;
        let body = request.into_inner();
        let page = self
            .app
            .list(
                principal,
                EventQuery {
                    after: body.after,
                    limit: body.limit.unwrap_or(50),
                },
            )
            .await
            .map_err(status)?;
        let events = page
            .events
            .into_iter()
            .map(wire)
            .collect::<Result<_, _>>()?;
        Ok(Response::new(proto::ListEventsResponse {
            events,
            next_after: page.next_after,
            has_more: page.has_more,
        }))
    }
}
