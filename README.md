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

## Architecture

```text
assets/
  commands.json.gz               # 3,035 generated Cloudflare OpenAPI commands (~479 KB)
  hand-written-commands.json.gz  # Built-in command metadata (~7.7 KB)
  schemas.json.gz                # Path/query/body schemas (~210 KB)
src/
  main.rs                        # Entrypoint & command dispatch
  registry.rs                    # Embedded gzip metadata loader, tree lookup, help & search
  parser.rs                      # Global/command flag parser, @file loader, type coercion
  executor.rs                    # Schema-driven API command executor & --dry-run engine
  api.rs                         # Cloudflare HTTP client (reqwest + rustls), retry & auto-ID resolution
  auth.rs                        # Token resolution, profile store, OAuth 2.0 PKCE & refresh
  output.rs                      # JSON stdout (colorized on TTY) & stderr logging
  commands/                      # Built-in commands (auth, cli, schema, docs, complete, d1, ai, init)
```

---

## Development & Testing

```bash
cargo test
cargo build --release
```

---

## License

Dual-licensed under either the [MIT License](https://opensource.org/licenses/MIT) or the [Apache License, Version 2.0](https://www.apache.org/licenses/LICENSE-2.0), at your option.
