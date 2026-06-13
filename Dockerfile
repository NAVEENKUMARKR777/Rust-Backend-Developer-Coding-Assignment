# ─── Stage 1: Builder ────────────────────────────────────────────────────────
FROM rust:1.82-slim-bookworm AS builder

# Install system dependencies needed for sqlx + openssl
RUN apt-get update && apt-get install -y \
    pkg-config \
    libssl-dev \
    && rm -rf /var/lib/apt/lists/*

WORKDIR /app

# Copy manifests first for dependency caching
COPY Cargo.toml Cargo.lock ./

# Create a dummy main.rs so cargo can fetch and cache dependencies
RUN mkdir src && echo 'fn main() {}' > src/main.rs
RUN cargo build --release 2>/dev/null || true
RUN rm -f target/release/deps/task_manager_api*

# Copy the real source code
COPY src ./src
COPY migrations ./migrations

# Build the real binary
RUN cargo build --release

# ─── Stage 2: Runtime ────────────────────────────────────────────────────────
FROM debian:bookworm-slim AS runtime

# Install runtime SSL libraries (needed by reqwest/sqlx)
RUN apt-get update && apt-get install -y \
    libssl3 \
    ca-certificates \
    && rm -rf /var/lib/apt/lists/*

WORKDIR /app

# Copy the compiled binary
COPY --from=builder /app/target/release/task-manager-api /app/task-manager-api

# Copy migrations (run on startup via sqlx::migrate!)
COPY --from=builder /app/migrations /app/migrations

# Expose the API port
EXPOSE 8080

# Run as non-root user for security
RUN useradd -m -u 1001 appuser
USER appuser

CMD ["/app/task-manager-api"]
