FROM rust:1.100.1-bookworm AS builder
WORKDIR /build
COPY . .
RUN cargo build --locked --release -p spector-server -p spector-map-data -p spector-road-graph -p spector-routing -p spector-route-matrix -p spector-geocoding -p spector-maps-delivery -p spector-simulation

FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates && rm -rf /var/lib/apt/lists/* && groupadd --gid 10001 spector && useradd --uid 10001 --gid 10001 --no-create-home spector
COPY --from=builder /build/target/release/spector-backend /usr/local/bin/spector-backend
COPY --from=builder /build/target/release/spector-map-data /usr/local/bin/spector-map-data
COPY --from=builder /build/target/release/spector-road-graph /usr/local/bin/spector-road-graph
COPY --from=builder /build/target/release/spector-routing /usr/local/bin/spector-routing
COPY --from=builder /build/target/release/spector-route-matrix /usr/local/bin/spector-route-matrix
COPY --from=builder /build/target/release/spector-geocoding /usr/local/bin/spector-geocoding
COPY --from=builder /build/target/release/spector-maps-delivery /usr/local/bin/spector-maps-delivery
COPY --from=builder /build/target/release/spector-simulation /usr/local/bin/spector-simulation
USER 10001:10001
EXPOSE 8080 50051 8081
ENTRYPOINT ["/usr/local/bin/spector-backend"]
