FROM rust:1-slim AS build
WORKDIR /app
COPY . .
RUN cargo build --release
FROM debian:bookworm-slim
COPY --from=build /app/target/release/example-api /usr/local/bin/example-api
ENV BIND=0.0.0.0:8080
EXPOSE 8080
CMD ["example-api"]
