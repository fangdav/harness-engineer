FROM rust:1.100-slim-bookworm AS build
WORKDIR /src
ENV SQLX_OFFLINE=true
COPY . .
RUN cargo build --release -p harness-server

FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates && rm -rf /var/lib/apt/lists/*
COPY --from=build /src/target/release/harness-server /usr/local/bin/harness-server
# The server writes no files and listens above port 1024, so it needs no root.
USER 65534:65534
ENV PORT=8080
EXPOSE 8080
CMD ["harness-server", "serve"]
