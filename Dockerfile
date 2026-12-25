# Rust 1.89 is the minimum the locked dependencies declare
# (uuid 1.29.3 sets rust-version 1.89.0, the icu crates set 1.88).
FROM rust:1.89-slim-bookworm AS build
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY src ./src
COPY assets ./assets
COPY build.rs ./build.rs
COPY openapi.yaml ./openapi.yaml
RUN cargo build --release --locked

FROM debian:bookworm-slim
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates curl \
    && rm -rf /var/lib/apt/lists/*
COPY --from=build /src/target/release/todaygmail-bot /usr/local/bin/todaygmail-bot
WORKDIR /data
COPY config.json /data/config.json
# Inside a container the server must bind every interface or the
# published port reaches nothing. The api key rule is unchanged: a
# non loopback bind still refuses to start until TODAYAI_API_KEY (or
# server.api_key in the mounted config.json) is set.
ENV TODAYAI_HOST=0.0.0.0
EXPOSE 8787
HEALTHCHECK --interval=30s --timeout=5s --start-period=10s \
    CMD curl -fsS http://127.0.0.1:8787/healthz || exit 1
ENTRYPOINT ["todaygmail-bot"]
CMD ["run"]
