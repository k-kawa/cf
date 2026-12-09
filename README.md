# cf — Pure Rust Cloudflare CLI

A standalone, **zero-Node.js-dependency** Cloudflare CLI written in Rust, designed to be compatible with [Cloudflare `cf` v1.0](https://github.com/cloudflare/cf).

Compiles to a single native binary with instant startup, full coverage of Cloudflare's 3,035+ public OpenAPI commands, and full compatibility with official `cf` credentials and workflows.

---

## Why?

Cloudflare's official `cf` v1.0 CLI requires Node.js (`>=22.23`) and ships dozens of megabytes of JavaScript dependencies. This project reimplements `cf` in 100% Rust with `rustls` so you get:

- **Zero runtime dependencies** — No Node.js, no npm, no system OpenSSL required.
- **Full API & built-in command coverage (3,035+ OpenAPI + all 51 hand-written commands)** — Embeds Cloudflare `cf` v1.0 OpenAPI command definitions and schemas (~700 KB gzipped) plus native Rust implementations of `auth`, `build`, `deploy`, `dev`, `init`, `migrate`, `workers`, `pages`, `previews`, `d1 migrations`, `ai run`, `access`, `tunnels`, `containers`, `registrar`, `cli`, `schema`, `docs`, `complete`, `tools`, and `--local` KV/R2/D1 resource simulation.
- **Drop-in credential compatibility** — Works seamlessly with `CLOUDFLARE_API_TOKEN` as well as existing `~/.config/cloudflare` OAuth profiles and directory bindings.
- **Built for humans & AI coding agents** — Pretty-printed JSON on `stdout` (clean JSON when piped), logs/prompts/errors on `stderr`, built-in command search (`cf cli search`), schema inspection (`cf schema`), and `--dry-run` on API operations.

---

## Installation

### Prebuilt Binaries (GitHub Releases)

Download the archive for your platform from [GitHub Releases](https://github.com/k-kawa/cf/releases):

| Platform | Architecture | Archive |
| --- | --- | --- |
| macOS | Apple Silicon (`arm64`) | `cf-v1.3.0-aarch64-apple-darwin.tar.gz` |
| macOS | Intel (`x86_64`) | `cf-v1.3.0-x86_64-apple-darwin.tar.gz` |
| Linux | `x86_64` | `cf-v1.3.0-x86_64-unknown-linux-gnu.tar.gz` |
| Linux | `arm64` | `cf-v1.3.0-aarch64-unknown-linux-gnu.tar.gz` |
| Windows | `x86_64` | `cf-v1.3.0-x86_64-pc-windows-msvc.zip` |

Example (macOS Apple Silicon):

```bash
curl -fsSL https://github.com/k-kawa/cf/releases/latest/download/cf-v1.3.0-aarch64-apple-darwin.tar.gz | tar -xz -C /usr/local/bin cf
```

### From Source

Requires Rust (`cargo` / `rustc`).

```bash
git clone https://github.com/k-kawa/cf.git
cd cf
cargo install --path .
```

Or build a stripped release binary directly:

```bash
cargo build --release
# Binary is at ./target/release/cf
```

> **Tip**: If `cf` conflicts with the Cloud Foundry CLI on your machine, you can symlink it as `cloudflare`:
> ```bash
> ln -s "$(which cf)" /usr/local/bin/cloudflare
> ```

---

## Quick Start

```bash
# 1. Authenticate via browser OAuth 2.0 PKCE
cf auth login

#    Or use an API token
export CLOUDFLARE_API_TOKEN="your-api-token"

# 2. Verify authentication and view accounts
cf auth whoami

# 3. Discover any of the 3,035+ Cloudflare commands
cf cli search "dns record"

# 4. Inspect the API schema for a command
cf schema dns records create

# 5. Preview requests safely with --dry-run
cf zones list --per-page 20 --dry-run
cf dns records create -z example.com \
  --body '{"type":"A","name":"www","content":"192.0.2.1","proxied":true}' \
  --dry-run

# 6. Search live Cloudflare documentation (no login required)
cf docs search "schedule a worker"
```

---

## Usage Examples

### Zones & DNS

```bash
# List zones (pipe directly to jq)
cf zones list --per-page 50 | jq '.[].name'

# List DNS records by domain name (-z resolves domain names to Zone IDs automatically)
cf dns records list -z example.com --type A

# Create a DNS record from a JSON file
cf dns records create -z example.com --body @record.json

# Delete a DNS record without confirmation prompt
cf dns records delete -z example.com <record-id> --force
```

### Workers KV, D1 & Workers AI

```bash
# Create a KV namespace (account_id is auto-resolved when you have a single account)
cf kv namespaces create --title my-kv --jurisdiction eu

# Manage D1 SQL migrations
cf d1 migrations create my-db "create users table"
cf d1 migrations list my-db
cf d1 migrations apply <database-id>

# Run a Workers AI model
cf ai run @cf/meta/llama-3.1-8b-instruct --prompt "Explain Rust ownership in one sentence."
```

### Project Scaffolding

```bash
cf init my-worker
```

Creates `cloudflare.config.ts`, `src/index.ts`, and `.gitignore`.

### Shell Completions

Dynamic completions cover all 3,000+ commands and flags:

```bash
# Zsh
cf complete zsh >> ~/.zshrc

# Bash
cf complete bash >> ~/.bashrc

# Fish
cf complete fish > ~/.config/fish/completions/cf.fish
```

---

## Authentication & Profiles

Credentials are resolved in the same order as official `cf`:

1. **`CLOUDFLARE_API_TOKEN`** environment variable
2. **OAuth profile** selected by:
   - `--profile <name>` flag
   - Nearest directory binding in `~/.config/cloudflare/profiles/directory-bindings.json`
   - `default` profile in `~/.config/cloudflare/config/default.json`

Expired OAuth tokens are automatically refreshed using the stored `refresh_token`.

| Command | Description |
| --- | --- |
| `cf auth login [--no-browser]` | Authenticate default profile via OAuth 2.0 PKCE |
| `cf auth logout` | Remove default profile credentials |
| `cf auth whoami` | Show authentication status, user email, and accounts |
| `cf auth list` | List saved profiles and active profile |
| `cf auth create <name>` | Create and authenticate a named profile |
| `cf auth delete <name>` | Delete a named profile |
| `cf auth activate <name>` | Bind a profile to the current directory |
| `cf auth deactivate` | Remove the current directory's profile binding |
| `cf auth scopes [filter]` | Show granted OAuth scopes |

---

## Global Flags & Environment Variables

### Global Flags

| Flag | Description |
| --- | --- |
| `-z, --zone <id\|domain>` | Zone ID or domain name (overrides `CLOUDFLARE_ZONE_ID`) |
| `--account-id <id>` | Account ID (overrides `CLOUDFLARE_ACCOUNT_ID`) |
| `--profile <name>` | Auth profile name |
| `-m, --mode <mode>` | Project configuration mode |
| `-q, --quiet` | Suppress non-essential output |
| `-h, --help` | Show help for any command or group |
| `-v, --version` | Show CLI version |

### Environment Variables

| Variable | Description |
| --- | --- |
| `CLOUDFLARE_API_TOKEN` | Bearer API token (highest auth priority) |
| `CLOUDFLARE_ACCOUNT_ID` | Default Account ID for `{account_id}` endpoints |
| `CLOUDFLARE_ZONE_ID` | Default Zone ID or domain name for `{zone_id}` endpoints |
| `CLOUDFLARE_API_BASE_URL` | Override API base URL (default: `https://api.cloudflare.com/client/v4`) |
| `NO_COLOR` | Disable ANSI colors in output |
| `CF_QUIET` | Set to `1` or `true` to suppress non-essential output |

---

## Compatibility Matrix (vs Official `cf` v1.0)

Status legend: **✅ Compatible** (native Rust implementation) · **🟡 Partial** (core workflow works, some edge features in progress) · **❌ Unsupported** (requires Node.js/Miniflare runtime or Cloudflare-internal flow)

### Generated OpenAPI Commands (3,035+ commands)

| Category | Status | Notes |
| --- | --- | --- |
| All 3,035+ `cf <product> [group…] <op>` commands | ✅ | Embedded OpenAPI metadata & schemas; `--dry-run`, `--body <json\|@file>`, `--force`, enum validation, nested dot flags, `{account_id}` & `{zone_id}` auto-resolution |
| JSON & text/binary API responses | ✅ | Envelope unwrapping, pretty JSON on stdout, logs/errors on stderr, `NO_COLOR`, `CF_QUIET` |
| Generated commands requiring `multipart/form-data` | ✅ | Automatically switches to `multipart/form-data` when `--file`/`--upload`/`--image`/`--certificate` points to a local file |

### Built-in (Hand-Written) Commands (51 commands)

| Command | Status | Notes |
| --- | --- | --- |
| `cf auth login` | ✅ | OAuth 2.0 PKCE browser flow, `--device`, `--scopes`, `--use-keyring` (AES-256-GCM), `--dry-run` |
| `cf auth logout` / `whoami` / `list` / `create` / `delete` / `activate` / `deactivate` | ✅ | Drop-in compatible with `~/.config/cloudflare/config/<profile>.json` & directory bindings |
| `cf auth scopes` | ✅ | Product-category grouping summary, `[product]` lookup, `--all`, and `--filter` |
| `cf cli search` / `cli telemetry status\|enable\|disable` | ✅ | Exact JSON parity on `--dry-run` & fast full-text command search |
| `cf schema [command..]` / `cf schema --list` | ✅ | Exact JSON schema parity with official `cf` |
| `cf docs search <query>` | ✅ | Live Cloudflare AI Docs Search API without login |
| `cf complete [bash\|zsh\|fish]` | ✅ | Dynamic completion across all 3,000+ commands & flags |
| `cf ai run <model>` | ✅ | Workers AI inference with `--prompt`, `--body`, `--dry-run` |
| `cf d1 migrations list\|create\|apply` | ✅ | Tracks applied migrations in `d1_migrations` (`--table`, `--dir`, `--pattern`, `--local`) |
| `cf build` | ✅ | Pure Rust TypeScript stripper & local ESM bundler → `.cloudflare/output/v1/` |
| `cf deploy` | ✅ | Multipart upload to Workers Scripts API, `--prebuilt`, `--secrets-file`, `--tag`, `--message`, `--dispatch-namespace`, cron schedules |
| `cf workers versions create` / `triggers deploy` / `check` / `types` | ✅ | Multipart version upload, cron trigger sync, config/entry validation, `.cloudflare/types/index.d.ts` generation |
| `cf pages deploy` / `previews deploy` | ✅ | Asset walk, manifest hashing, multipart Direct Upload & preview alias deployment |
| `cf migrate` | ✅ | Converts `wrangler.toml` / `wrangler.jsonc` (including `[env.*]` mode branches) → `cloudflare.config.ts` and migrates `package.json` scripts |
| `cf init` / `cf init workers` | ✅ | Scaffolds new Worker projects (`cloudflare.config.ts`, `src/index.ts`, `tsconfig.json`, `package.json`) and autoconfigures existing Next.js/Astro/SvelteKit/Hono/Vite/static projects |
| `cf dev` | 🟡 | Local HTTP dev server with static asset serving & MIME types; full `workerd` JS execution requires `workerd` runtime |
| `cf access curl\|login\|token\|tcp\|ssh-config\|ssh-gen` | ✅ | Full `cloudflared` integration + `--dry-run` |
| `cf tunnels diag\|login\|quick-start\|ready\|run\|tail` | ✅ | Full `cloudflared` integration + `--dry-run` |
| `cf containers build\|push\|images list\|images delete\|ssh` | ✅ | Docker/OCI integration, Cloudflare Registry auth, API management + `--dry-run` |
| `cf registrar registrations create` | ✅ | Cloudflare Registrar API + `--dry-run` |
| `cf tools` | ✅ | Reports Rust CLI info & companion binaries (`cloudflared`, `docker`, `sqlite3`, `git`, `curl`) |

### Local Simulation & Special Flags

| Feature | Status | Notes |
| --- | --- | --- |
| `--local` & `--persist-to` for KV (namespaces, keys, values, TTL, bulk get) | ✅ | Persisted local store in `~/.config/cloudflare/state` |
| `--local` & `--persist-to` for R2 (buckets, objects get/put/list/delete/bulk delete) | ✅ | Persisted local blobs & metadata |
| `--local` & `--persist-to` for D1 (`raw`, `query`, `migrations list/apply`) | ✅ | Local SQLite database via `sqlite3` |
| `--local` for Durable Objects / Workflows live Miniflare peers | ❌ | Requires Node.js Miniflare runtime |
| `--temporary-account` / `--event-code` | ❌ | Cloudflare ephemeral claim-deployment flow not implemented |

---

## How It Is Implemented

### 1. Data-Driven OpenAPI Execution Engine
Rather than generating 3,000+ Rust source files (which would bloat compile times and binary size), `cf` embeds the official Cloudflare `cf` v1.0 OpenAPI metadata and schemas directly into the binary as gzip-compressed assets (`include_bytes!`, ~700 KB total):

- `assets/commands.json.gz` — 3,035 generated Cloudflare OpenAPI command definitions (~479 KB)
- `assets/hand-written-commands.json.gz` — 51 built-in command definitions (~7.7 KB)
- `assets/schemas.json.gz` — path, query, and request body schemas (~210 KB)

At runtime, `src/registry.rs` lazily inflates and indexes the command tree in memory via `OnceLock`. A single schema-driven engine (`src/parser.rs` + `src/executor.rs`) handles:

- Longest-prefix command resolution (`cf <product> [group…] <operation>`)
- Command-specific boolean/scalar/JSON flag parsing, `@file` loading, `enum` validation, and dot-nested JSON body construction
- Automatic splitting of CLI flags into URL path params, query parameters (mapping kebab-case flags to snake_case or dotted query keys such as `account.id`), JSON bodies, or `multipart/form-data` uploads
- Exact `--dry-run` request previews without hitting the network

### 2. Pure Rust Networking, Auth, & Crypto
- **HTTP & TLS (`src/api.rs`)**: Uses `reqwest` (`blocking` + `rustls`), eliminating both Node.js and system OpenSSL dependencies. Handles Cloudflare API envelope unwrapping (`{ success, result, result_info, errors }`), retry with exponential backoff / `Retry-After` on `408`/`429`/`5xx`, and automatic resolution of `{account_id}` and `{zone_id}` (accepting either a 32-char hex ID or a domain name).
- **Auth & Keyring (`src/auth.rs`)**: Implements OAuth 2.0 PKCE browser login (using a lightweight `std::net::TcpListener` callback server on `127.0.0.1:8877`), OAuth 2.0 Device Authorization Grant (`--device`), automatic `refresh_token` renewal, and optional AES-256-GCM credential encryption (`--use-keyring` + macOS Keychain).

### 3. Zero-Node.js Build, Config, & Local Simulation
- **TypeScript Stripper & ESM Bundler (`src/ts_strip.rs`)**: Strips TypeScript type annotations (`import type`, `interface`, `type`, parameter/return/variable annotations, `as` assertions) and inlines relative local imports (`./...`) in Pure Rust so `cf build` and `cf deploy` produce valid Cloudflare Workers ES Modules (`.cloudflare/output/v1/index.mjs`) without Node.js or esbuild.
- **Unified Config Loader (`src/config.rs`)**: Parses `cloudflare.config.ts` (including `defineConfig({ ... })`), `wrangler.toml`, `wrangler.jsonc`, and `wrangler.json` with `-m/--mode` environment overrides.
- **Local Resource Simulation (`src/local.rs`)**: Emulates KV (with TTL expiration), R2 (blobs + metadata + bulk delete), and D1 (local SQLite via `sqlite3`) under `~/.config/cloudflare/state` (or `--persist-to <dir>`) when `--local` is passed, refusing to fall through to production for unsupported operations.
- **Companion Binary Delegation**: `cf access *` and `cf tunnels *` delegate to `cloudflared`, and `cf containers *` delegates image build/push to `docker` while calling Cloudflare's Container Registry API directly.

### Project Layout

```text
assets/
  commands.json.gz               # 3,035 generated Cloudflare OpenAPI commands (~479 KB)
  hand-written-commands.json.gz  # 51 built-in command specs (~7.7 KB)
  schemas.json.gz                # Path/query/body schemas (~210 KB)
src/
  main.rs                        # Entrypoint, dispatch, unit & mock-API E2E tests
  registry.rs                    # Embedded gzip metadata loader, tree lookup, help & search
  parser.rs                      # Global/command flag parser, @file loader, type coercion, nested JSON
  executor.rs                    # Schema-driven API executor, enum validation, multipart & --dry-run
  api.rs                         # Cloudflare HTTP client (reqwest + rustls), retries & auto-ID resolution
  auth.rs                        # Token resolution, profile store, OAuth PKCE/device, AES-GCM keyring
  config.rs                      # cloudflare.config.ts / wrangler.toml / wrangler.jsonc parser
  ts_strip.rs                    # Pure Rust TypeScript stripper & local ESM bundler
  local.rs                       # --local persisted KV, R2, and D1 simulation
  output.rs                      # JSON stdout (colorized on TTY) & stderr logging
  commands/                      # All 51 built-in commands:
    access.rs, ai.rs, auth.rs, cli.rs, complete.rs, containers.rs,
    d1.rs, docs.rs, init.rs, migrate.rs, pages.rs, registrar.rs,
    schema.rs, tools.rs, tunnels.rs, workers.rs
```

---

## How Compatibility Is Guaranteed

1. **Single Source of Truth from Official Metadata**: Because all 3,035+ API command definitions and schemas are sourced directly from official `cf` v1.0's generated OpenAPI metadata, command paths, option names, HTTP methods, endpoint templates, and `cf schema` outputs stay structurally aligned by construction.
2. **Automated 51/51 Built-in Command Coverage Test**: The unit test `all_51_hand_written_commands_are_dispatched_by_builtin_handler` iterates over every entry in `hand-written-commands.json` and verifies that every single one is routed and handled by `try_handle_builtin`. Any missing or broken built-in command immediately fails `cargo test` and CI.
3. **Exact JSON Parity Verification Against Official `cf`**: Representative commands across GET/POST/DELETE, path/query/body params, `schema`, `cli search --dry-run`, and `auth list` are compared side-by-side against the official Node.js `cf` binary under `NO_COLOR=1 CF_QUIET=1` to verify **exact JSON equivalence** (field names, value types, `pathParams`, `query`, `bodyKind`, and `stdout`/`stderr` separation).
4. **Drop-in Credential & Output Contract**: Reads and writes the exact same `~/.config/cloudflare/config/<profile>.json` and `~/.config/cloudflare/profiles/directory-bindings.json` files as official `cf`, follows the same credential precedence (`CLOUDFLARE_API_TOKEN` → `--profile` → directory binding → `default`), and guarantees structured JSON on `stdout` even when `--quiet` / `CF_QUIET=1` is set.
5. **Mock Cloudflare API E2E Tests & Multi-Platform CI**: `src/main.rs` spins up a local `TcpListener` mock Cloudflare API server to test real HTTP requests end-to-end—verifying `Authorization: Bearer` headers, single-account auto-resolution, domain-to-Zone-ID lookup, `503` retry recovery, and envelope unwrapping. GitHub Actions runs `cargo test` on every push/PR and builds native release binaries across all 5 target platforms (`aarch64-apple-darwin`, `x86_64-apple-darwin`, `x86_64-unknown-linux-gnu`, `aarch64-unknown-linux-gnu`, `x86_64-pc-windows-msvc`).

---

## Development & Testing

```bash
cargo test
cargo build --release
```

---

## License

Dual-licensed under either the [MIT License](https://opensource.org/licenses/MIT) or the [Apache License, Version 2.0](https://www.apache.org/licenses/LICENSE-2.0), at your option.
