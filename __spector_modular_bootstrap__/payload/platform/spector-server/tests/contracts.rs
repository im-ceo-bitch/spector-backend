use axum::{
    body::{to_bytes, Body},
    http::{Request, StatusCode},
    Router,
};
use serde_json::{json, Value};
use spector_api::{
    grpc::GrpcCore,
    http,
    proto::{self, core_service_client::CoreServiceClient},
    App,
};
use spector_config::AuthRegistry;
use spector_storage::PostgresStore;
use std::{sync::Arc, time::Duration};
use tonic::{Code, Request as GrpcRequest};
use tower::ServiceExt;
use uuid::Uuid;

const A: &str = "tenant_A_write_0123456789abcdef0123456789";
const B: &str = "tenant_B_write_0123456789abcdef0123456789";
const READ: &str = "tenant_A_read__0123456789abcdef0123456789";

async fn rest(
    app: &Router,
    method: &str,
    path: &str,
    token: Option<&str>,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let mut req = Request::builder().method(method).uri(path);
    if let Some(token) = token {
        req = req.header("authorization", format!("Bearer {token}"));
    }
    let request = if let Some(body) = body {
        req.header("content-type", "application/json")
            .body(Body::from(body.to_string()))
            .unwrap()
    } else {
        req.body(Body::empty()).unwrap()
    };
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let body = to_bytes(response.into_body(), 16 * 1024 * 1024)
        .await
        .unwrap();
    (status, serde_json::from_slice(&body).unwrap())
}

fn grpc_request<T>(body: T, token: &str) -> GrpcRequest<T> {
    let mut request = GrpcRequest::new(body);
    request
        .metadata_mut()
        .insert("authorization", format!("Bearer {token}").parse().unwrap());
    request
}

#[tokio::test]
#[ignore = "requires disposable PostgreSQL in TEST_DATABASE_URL"]
async fn rest_and_grpc_share_auth_and_durable_events() {
    let url = std::env::var("TEST_DATABASE_URL").expect("test database required");
    let store = Arc::new(PostgresStore::connect(&url, 6).await.unwrap());
    store.migrate().await.unwrap();
    let (a, b) = (Uuid::new_v4(), Uuid::new_v4());
    let auth = AuthRegistry::from_json(
        &json!([
            {"tenant_id":a,"token":A,"scope":"read_write"},
            {"tenant_id":b,"token":B,"scope":"read_write"},
            {"tenant_id":a,"token":READ,"scope":"read_only"}
        ])
        .to_string(),
    )
    .unwrap();
    let app = App::new(store, auth, 16, Duration::from_secs(5));
    let router = http::router(app.clone(), Duration::from_secs(5));
    assert_eq!(
        rest(&router, "GET", "/health/live", None, None).await.0,
        StatusCode::OK
    );
    assert_eq!(
        rest(&router, "GET", "/health/ready", None, None).await.0,
        StatusCode::OK
    );
    assert_eq!(
        rest(&router, "GET", "/v1/info", None, None).await.0,
        StatusCode::UNAUTHORIZED
    );
    let event = json!({"kind":"core.probe","idempotency_key":"cross-api","payload":{"value":42}});
    assert_eq!(
        rest(
            &router,
            "POST",
            "/v1/events",
            Some(READ),
            Some(event.clone())
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    let (status, data) = rest(&router, "POST", "/v1/events", Some(A), Some(event.clone())).await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(data["event"]["tenant_id"], a.to_string());
    let event_id = data["event"]["event_id"].as_str().unwrap().to_owned();
    let (_, isolated) = rest(&router, "GET", "/v1/events", Some(B), None).await;
    assert_eq!(isolated["events"].as_array().unwrap().len(), 0);
    assert_eq!(
        rest(&router, "GET", "/v1/events?limit=101", Some(A), None)
            .await
            .0,
        StatusCode::BAD_REQUEST
    );

    // Real gRPC network transport on an ephemeral loopback port.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (stop_tx, stop_rx) = tokio::sync::oneshot::channel();
    let task = tokio::spawn(async move {
        tonic::transport::Server::builder()
            .add_service(GrpcCore::new(app).service())
            .serve_with_incoming_shutdown(
                tokio_stream::wrappers::TcpListenerStream::new(listener),
                async {
                    let _ = stop_rx.await;
                },
            )
            .await
            .unwrap()
    });
    let mut client = CoreServiceClient::connect(format!("http://{addr}"))
        .await
        .unwrap();
    assert_eq!(
        client
            .get_info(proto::InfoRequest {})
            .await
            .unwrap_err()
            .code(),
        Code::Unauthenticated
    );
    let replay = client
        .append_event(grpc_request(
            proto::AppendEventRequest {
                kind: "core.probe".into(),
                idempotency_key: "cross-api".into(),
                payload_json: "{\"value\":42}".into(),
            },
            A,
        ))
        .await
        .unwrap()
        .into_inner();
    assert!(!replay.created);
    assert_eq!(replay.event.unwrap().event_id, event_id);
    let conflict = client
        .append_event(grpc_request(
            proto::AppendEventRequest {
                kind: "core.probe".into(),
                idempotency_key: "cross-api".into(),
                payload_json: "{\"value\":43}".into(),
            },
            A,
        ))
        .await
        .unwrap_err();
    assert_eq!(conflict.code(), Code::AlreadyExists);
    let page = client
        .list_events(grpc_request(
            proto::ListEventsRequest {
                after: 0,
                limit: None,
            },
            READ,
        ))
        .await
        .unwrap()
        .into_inner();
    assert_eq!(page.events.len(), 1);
    assert_eq!(page.events[0].event_id, event_id);
    let (status, repeat) = rest(&router, "POST", "/v1/events", Some(A), Some(event)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(repeat["created"], false);
    drop(client);
    stop_tx.send(()).unwrap();
    tokio::time::timeout(Duration::from_secs(5), task)
        .await
        .unwrap()
        .unwrap();
}

#[tokio::test]
#[ignore = "requires disposable PostgreSQL in TEST_DATABASE_URL"]
async fn telemetry_rest_auth_cache_isolation_and_history() {
    let url = std::env::var("TEST_DATABASE_URL").expect("test database required");
    let store = Arc::new(PostgresStore::connect(&url, 6).await.unwrap());
    store.migrate().await.unwrap();
    let (a, b, v) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
    let auth = AuthRegistry::from_json(
        &json!([
            {"tenant_id":a,"token":A,"scope":"read_write"},
            {"tenant_id":b,"token":B,"scope":"read_write"},
            {"tenant_id":a,"token":READ,"scope":"read_only"}
        ])
        .to_string(),
    )
    .unwrap();
    let app =
        App::new(store.clone(), auth, 16, Duration::from_secs(5)).with_telemetry(store.clone());
    let router = http::router(app, Duration::from_secs(5));
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64;
    let sample = Uuid::new_v4();
    let payload = json!({"vehicle_id":v,"fixes":[{"sample_id":sample,"recorded_at_ms":now-1000,"coordinate":{"lon":46.67,"lat":24.7},"accuracy_m":5,"speed_mps":2,"heading_deg":90}]});
    let endpoint = "/v1/telemetry/fixes";
    assert_eq!(
        rest(&router, "POST", endpoint, None, Some(payload.clone()))
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        rest(&router, "POST", endpoint, Some(READ), Some(payload.clone()))
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    let (status, created) = rest(&router, "POST", endpoint, Some(A), Some(payload.clone())).await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(
        created["latest"]["record"]["fix"]["sample_id"],
        sample.to_string()
    );
    assert_eq!(
        rest(&router, "POST", endpoint, Some(A), Some(payload.clone()))
            .await
            .0,
        StatusCode::OK
    );
    let mut conflicting = payload.clone();
    conflicting["fixes"][0]["accuracy_m"] = json!(6);
    assert_eq!(
        rest(&router, "POST", endpoint, Some(A), Some(conflicting))
            .await
            .0,
        StatusCode::CONFLICT
    );
    let mut outside = payload.clone();
    outside["fixes"][0]["sample_id"] = json!(Uuid::new_v4());
    outside["fixes"][0]["coordinate"]["lat"] = json!(50);
    assert_eq!(
        rest(&router, "POST", endpoint, Some(A), Some(outside))
            .await
            .0,
        StatusCode::BAD_REQUEST
    );
    let path = format!("/v1/telemetry/vehicles/{v}/location");
    let (_, foreign) = rest(&router, "GET", &path, Some(B), None).await;
    assert!(foreign["location"].is_null());
    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .uri(&path)
                .header("authorization", format!("Bearer {READ}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()["cache-control"], "private, no-store");
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1024 * 1024).await.unwrap())
            .unwrap();
    assert_eq!(body["location"]["record"]["vehicle_id"], v.to_string());
    let history = format!(
        "/v1/telemetry/vehicles/{v}/history?from_ms={}&to_ms={}&limit=1",
        now - 2000,
        now + 1
    );
    let (_, page) = rest(&router, "GET", &history, Some(READ), None).await;
    assert_eq!(page["records"].as_array().unwrap().len(), 1);
    let nearby = "/v1/telemetry/nearby?lon=46.67&lat=24.7&radius_m=100&max_age_seconds=30";
    let (_, locations) = rest(&router, "GET", nearby, Some(A), None).await;
    assert_eq!(locations["locations"].as_array().unwrap().len(), 1);
    let (_, locations) = rest(&router, "GET", nearby, Some(B), None).await;
    assert_eq!(locations["locations"].as_array().unwrap().len(), 0);
    let (_, info) = rest(&router, "GET", "/v1/info", Some(A), None).await;
    assert!(info["capabilities"]
        .as_array()
        .unwrap()
        .contains(&json!("location_telemetry_rest_v1")));
    assert_eq!(
        rest(
            &router,
            "GET",
            "/v1/telemetry/vehicles/not-a-uuid/location",
            Some(A),
            None
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    store.close().await;
}
