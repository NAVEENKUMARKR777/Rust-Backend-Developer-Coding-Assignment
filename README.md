# Task Manager API

A Rust backend API for task management with two-factor authentication, role-based access control, and Redis caching.

## Stack

| Layer | Technology |
|---|---|
| Language | Rust 2021 (stable 1.82+) |
| Web Framework | Axum 0.7 |
| Async Runtime | Tokio |
| Database | PostgreSQL 16 |
| ORM / Queries | SQLx 0.8 (compile-time checked) |
| Migrations | SQLx built-in migrate! macro |
| Password Hashing | Argon2 |
| JWT | jsonwebtoken |
| Cache | Redis 7 (deadpool-redis) |
| Containerization | Docker + Docker Compose |

---

## Quick Start (Docker — Recommended)

```bash
# Clone and enter directory
cd task-manager-api

# Copy env file
cp .env.example .env

# Start all services (PostgreSQL + Redis + API)
docker compose up --build

# API is now available at http://localhost:8080
```

---

## Local Development (without Docker)

### Prerequisites
- Rust 1.82+ (`rustup update stable`)
- PostgreSQL running locally
- Redis running locally
- `sqlx-cli` (optional, for manual migration management)

### Setup

```bash
# Copy and configure environment
cp .env.example .env
# Edit .env with your local DATABASE_URL and REDIS_URL

# Run the application (migrations run automatically on startup)
cargo run
```

---

## Validation Workflow

Complete this flow in order using `curl` or Postman. The API runs on `http://localhost:8080`.

### Step 1 — Create seed users (Admin + James Bond)

```bash
curl -s -X POST http://localhost:8080/seed/users | jq
```

Expected:
```json
{
  "message": "Seed complete",
  "users": [
    { "email": "admin@example.com",        "role": "admin", "user_id": "<ADMIN_ID>",  "status": "created" },
    { "email": "jamesbond@example.com",    "role": "staff", "user_id": "<BOND_ID>",   "status": "created" }
  ]
}
```

> **Save the `user_id` for `jamesbond@example.com` — you will need it in Step 6.**


---

### Step 2 — Login as Admin (triggers 2FA)

```bash
curl -s -X POST http://localhost:8080/auth/login \
  -H "Content-Type: application/json" \
  -d '{"email":"admin@example.com","password":"admin123"}' | jq
```

Expected (note: **no JWT returned yet**):
```json
{
  "message": "2FA challenge created. Check /dev/email-logs/latest for your code.",
  "challenge_id": "<ADMIN_CHALLENGE_ID>"
}
```

---

### Step 3 — Retrieve the verification code

```bash
# Admin email filter:
curl -s "http://localhost:8080/dev/email-logs/latest?email=admin@example.com" | jq
# Or without filter (returns most recent for any user):
curl -s http://localhost:8080/dev/email-logs/latest | jq
```

Copy the 6-digit code from the `body` field.

---

### Step 4 — Verify 2FA and get Admin JWT

```bash
curl -s -X POST http://localhost:8080/auth/verify-2fa \
  -H "Content-Type: application/json" \
  -d '{"challenge_id":"<ADMIN_CHALLENGE_ID>","code":"<6_DIGIT_CODE>"}' | jq
```

Expected:
```json
{
  "message": "Authentication successful",
  "access_token": "<ADMIN_JWT>",
  "token_type": "Bearer"
}
```

Save `ADMIN_JWT` for the following steps.

---

### Step 5 — Create exactly 5 tasks as Admin

Run this 5 times (varying priority: high, medium, low, medium, high):

```bash
# Task 1 - high priority
curl -s -X POST http://localhost:8080/tasks \
  -H "Authorization: Bearer <ADMIN_JWT>" \
  -H "Content-Type: application/json" \
  -d '{"title":"Task One","description":"First task","priority":"high"}' | jq

# Task 2 - medium priority
curl -s -X POST http://localhost:8080/tasks \
  -H "Authorization: Bearer <ADMIN_JWT>" \
  -H "Content-Type: application/json" \
  -d '{"title":"Task Two","description":"Second task","priority":"medium"}' | jq

# Task 3 - low priority
curl -s -X POST http://localhost:8080/tasks \
  -H "Authorization: Bearer <ADMIN_JWT>" \
  -H "Content-Type: application/json" \
  -d '{"title":"Task Three","description":"Third task","priority":"low"}' | jq

# Task 4 - medium priority
curl -s -X POST http://localhost:8080/tasks \
  -H "Authorization: Bearer <ADMIN_JWT>" \
  -H "Content-Type: application/json" \
  -d '{"title":"Task Four","description":"Fourth task","priority":"medium"}' | jq

# Task 5 - high priority
curl -s -X POST http://localhost:8080/tasks \
  -H "Authorization: Bearer <ADMIN_JWT>" \
  -H "Content-Type: application/json" \
  -d '{"title":"Task Five","description":"Fifth task","priority":"high"}' | jq
```

Save the `task_id` from the first 3 responses.

---

### Step 6 — James Bond's user ID (from Step 1)

The `POST /seed/users` response already contains `user_id` for each user.
Copy the `user_id` for `jamesbond@example.com` from the Step 1 response.

---

### Step 7 — Assign exactly 3 tasks to James Bond

```bash
curl -s -X POST http://localhost:8080/tasks/assign \
  -H "Authorization: Bearer <ADMIN_JWT>" \
  -H "Content-Type: application/json" \
  -d '{
    "task_ids": ["<TASK_1_ID>", "<TASK_2_ID>", "<TASK_3_ID>"],
    "user_id": "<JAMES_BOND_USER_ID>"
  }' | jq
```

Expected:
```json
{ "message": "Tasks assigned", "assigned_count": 3 }
```

---

### Step 8 — Login as James Bond (triggers 2FA)

```bash
curl -s -X POST http://localhost:8080/auth/login \
  -H "Content-Type: application/json" \
  -d '{"email":"jamesbond@example.com","password":"bond007"}' | jq
```

```bash
# Use email filter to avoid getting admin's code if both login at same time:
curl -s "http://localhost:8080/dev/email-logs/latest?email=jamesbond@example.com" | jq
```

Verify:

```bash
curl -s -X POST http://localhost:8080/auth/verify-2fa \
  -H "Content-Type: application/json" \
  -d '{"challenge_id":"<BOND_CHALLENGE_ID>","code":"<6_DIGIT_CODE>"}' | jq
```

Save `BOND_JWT`.

---

### Step 9 — James Bond tries to create a task (must fail 403)

```bash
curl -s -X POST http://localhost:8080/tasks \
  -H "Authorization: Bearer <BOND_JWT>" \
  -H "Content-Type: application/json" \
  -d '{"title":"Bond Task","priority":"low"}' | jq
```

Expected: **HTTP 403 Forbidden**
```json
{ "error": "Only admins can create tasks" }
```

---

### Step 10 — James Bond views his tasks (cache MISS)

```bash
curl -s -X GET http://localhost:8080/tasks/view-my-tasks \
  -H "Authorization: Bearer <BOND_JWT>" | jq
```

Expected response:
```json
{
  "user": {
    "email": "jamesbond@example.com",
    "role": "staff"
  },
  "tasks": [
    {
      "id": "...",
      "title": "Task One",
      "status": "todo",
      "priority": "high",
      "assigned_to": "jamesbond@example.com"
    },
    {
      "id": "...",
      "title": "Task Two",
      "status": "todo",
      "priority": "medium",
      "assigned_to": "jamesbond@example.com"
    },
    {
      "id": "...",
      "title": "Task Three",
      "status": "todo",
      "priority": "low",
      "assigned_to": "jamesbond@example.com"
    }
  ],
  "summary": {
    "total_assigned_tasks": 3
  },
  "cache": {
    "hit": false
  }
}
```

---

### Step 11 — Call again (cache HIT)

```bash
curl -s -X GET http://localhost:8080/tasks/view-my-tasks \
  -H "Authorization: Bearer <BOND_JWT>" | jq '.cache'
```

Expected:
```json
{ "hit": true }
```

---

## Running Tests

```bash
# Unit + integration tests (requires local PG + Redis)
cargo test -- --test-threads=1

# With custom test DB
TEST_DATABASE_URL=postgres://postgres:postgres@localhost:5432/taskdb_test \
TEST_REDIS_URL=redis://127.0.0.1:6379 \
cargo test -- --test-threads=1
```

---

## API Reference

| Method | Path | Auth | Role | Description |
|---|---|---|---|---|
| POST | `/seed/users` | None | — | Create Admin and James Bond, returns user_ids |
| POST | `/auth/login` | None | — | Start 2FA flow, returns challenge_id (no JWT) |
| GET | `/dev/email-logs/latest?email=` | None | — | Dev: view latest OTP email (optional email filter) |
| POST | `/auth/verify-2fa` | None | — | Verify OTP, returns JWT |
| POST | `/tasks` | Bearer | admin | Create a task |
| POST | `/tasks/assign` | Bearer | admin | Assign tasks to a user, invalidates cache |
| GET | `/tasks/view-my-tasks` | Bearer | any | View own tasks (per-user Redis cache) |
| GET | `/health` | None | — | Health check |

---

## Caching Design

- **Backend**: Redis 7 (deadpool-redis connection pool)
- **Key format**: `tasks:user:{user_id}`
- **TTL**: 5 minutes
- **Invalidation**: Any call to `POST /tasks/assign` targeting a user immediately deletes their cache key
- **Fallback**: If Redis is unreachable the endpoint degrades gracefully and always loads from DB (logged as WARN)

---

## Final Validation Response

```json
{
  "user": {
    "email": "jamesbond@example.com",
    "role": "staff"
  },
  "tasks": [
    {
      "id": "...",
      "title": "Task One",
      "status": "todo",
      "priority": "high",
      "assigned_to": "jamesbond@example.com",
      "created_at": "..."
    },
    {
      "id": "...",
      "title": "Task Two",
      "status": "todo",
      "priority": "medium",
      "assigned_to": "jamesbond@example.com",
      "created_at": "..."
    },
    {
      "id": "...",
      "title": "Task Three",
      "status": "todo",
      "priority": "low",
      "assigned_to": "jamesbond@example.com",
      "created_at": "..."
    }
  ],
  "summary": {
    "total_assigned_tasks": 3
  },
  "cache": {
    "hit": true
  }
}
```
