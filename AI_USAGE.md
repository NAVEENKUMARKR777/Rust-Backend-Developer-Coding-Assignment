# AI Usage

## Tools Used

### Claude (Anthropic) — Antigravity IDE
Used as the primary coding assistant throughout the entire project.

### What AI Generated
- Initial project scaffold (Cargo.toml, directory structure)
- Boilerplate code for Axum handler signatures, SQLx query patterns, and middleware extractors
- Argon2 password hashing and JWT encoding/decoding patterns
- Docker multi-stage build structure and Docker Compose service definitions
- Integration test scaffold using `tower::ServiceExt::oneshot`
- README.md validation workflow documentation

### What Was Manually Designed / Verified

1. **Architecture decisions**: The choice to store OTP hash (not plaintext) in `login_challenges`, how cache invalidation is triggered precisely at assignment time, and the graceful Redis fallback pattern were all explicit design choices.

2. **Security**: Verified that:
   - Passwords are hashed with Argon2id before storage (not bcrypt, as Argon2 is stronger)
   - OTP codes are also hashed before storage (not stored in plaintext)
   - JWT claims include `exp` and are validated by `jsonwebtoken`'s `Validation::default()`
   - The `used` flag on login challenges prevents OTP reuse even within the expiry window

3. **Business rule enforcement**: The 403-return path for staff users attempting to create tasks and the exact response shape matching the assignment specification were hand-verified.

4. **Cache design**: The approach of serialising the full response body to Redis and patching `cache.hit = true` on the way out (instead of caching only the task list) was a deliberate choice to exactly match the specified response shape.

5. **Test design**: The integration test ordering (seed → login → create tasks → assign → view → cache) mirrors the real validation workflow and was structured to be deterministic with `--test-threads=1`.

### What Was NOT Delegated to AI
- The exact SQL migration column constraints (CHECK constraints on enums, NOT NULL decisions)
- The decision to use `deadpool-redis` over `redis::aio::ConnectionManager` for connection pooling
- The graceful Redis degradation strategy (warn + continue vs. error out)
- Ensuring the Docker healthcheck dependency order is correct (api waits for both `postgres:healthy` and `redis:healthy`)
