# VaultBook Lite

Pure-Rust, zero-npm, read-only Polymarket CLOB V2 L2 orderbook watcher, latency monitor, and deterministic shadow/dry-run simulator with compile-time egress host allowlisting.

[![CI & Forensic Audit](https://github.com/franvault/vaultbook-lite/actions/workflows/ci.yml/badge.svg)](https://github.com/franvault/vaultbook-lite/actions/workflows/ci.yml)
[![License: MIT OR Apache-2.0](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg)](#license)
[![Unsafe Forbidden](https://img.shields.io/badge/unsafe-forbidden-brightgreen.svg)](SECURITY.md)

![VaultBook Lite live Polymarket CLOB V2 TUI](docs/tui-live.png)

---

## Context

In 2026, supply-chain attacks targeting Polymarket tooling (`MAL-2026-4216` across 9 malicious npm packages, the compromised `dev-protocol` org, and drainer forks such as `polymarket-kit`) abused Node/npm install hooks and `.env` readers to exfiltrate private keys.

VaultBook Lite is a minimal, local-first baseline built for engineers who want to inspect live CLOB V2 orderbooks, measure feed latency/gaps, and simulate execution slippage without installing Node/Python or loading any keys:

| Attack Surface | Typical Drainer / Wrapper | VaultBook Lite |
| :--- | :--- | :--- |
| **Runtime / Install Hooks** | Node/npm (`postinstall`) or Python packages | Pure Rust (`#![forbid(unsafe_code)]`), no `build.rs`, no JS/Python |
| **Network Egress** | Unrestricted HTTP/WS, redirects enabled | Compile-time allowlist (4 Polymarket read-only hosts), redirects disabled |
| **Secrets & Signing** | Reads `.env` / `PRIVATE_KEY` upfront | Zero env reads, zero signing code, zero HTTP `POST`/`PUT`/`DELETE` |
| **Auditability** | Closed binaries or large dependency trees | ~900 LOC across 8 modules, pinned `Cargo.lock`, automated audit script |

See [`SECURITY.md`](SECURITY.md) for the full threat model, including explicit trust boundaries and what Lite does **not** mitigate.

---

## Features

- **Polymarket CLOB V2 Ingestion:** Auto-discovers top active markets via Gamma API (or explicit `--token-id`), fetches initial REST L2 snapshots, and streams live `book`, `price_change`, `last_trade_price`, and `tick_size_change` deltas over WSS (`rustls`, no OpenSSL required) with mandatory 10-second `PING`/`PONG` heartbeat and exponential backoff reconnects.
- **Fixed-Point L2 Orderbook:** Stores levels in integer micro-dollar ticks (`1_000_000 = $1.00`) inside a `BTreeMap`, preventing unsorted wire frames and floating-point key drift.
- **Terminal Watcher (`ratatui`):** Displays live asks/bids with ASCII depth bars, spread (absolute and bps), rolling `p50`/`p95`/`p99` latency, `PING`/`PONG` RTT, reconnect counters, and feed silence/gap detection.
- **Deterministic Shadow / Dry-Run Simulator:** Walks live L2 liquidity for a configurable notional (default `$250` USDC) to compute exact VWAP, adverse slippage in bps vs. mid, and consumed levels.
- **Local SQLite Audit Trail (`rusqlite` bundled, WAL mode):** Persists latency snapshots, connection/gap events, and shadow simulations to local disk.
- **Hardcoded Egress Allowlist (`src/allowlist.rs`):** Only permits:
  - `https://clob.polymarket.com`
  - `https://gamma-api.polymarket.com`
  - `wss://ws-subscriptions-clob.polymarket.com`
  - `wss://ws-live-data.polymarket.com`

---

## Verify Zero-Exfiltration in 2 Minutes

Audit the repository locally before running a binary:

### Linux / macOS
```bash
git clone https://github.com/franvault/vaultbook-lite.git
cd vaultbook-lite
chmod +x ./scripts/audit.sh
./scripts/audit.sh
```

### Windows (PowerShell)
```powershell
git clone https://github.com/franvault/vaultbook-lite.git
cd vaultbook-lite
powershell -ExecutionPolicy Bypass -File .\scripts\audit.ps1
```

The script verifies:
1. Zero `.js`, `.ts`, `.py`, `package.json`, or `build.rs` files exist in the repository.
2. `Cargo.lock` is present and dependency duplicates are printed (`cargo tree --duplicates`, plus `cargo audit` if installed).
3. Zero occurrences of `std::env::var`, `std::env::vars`, `dotenv`, `Command::new`, `.post(`, `.put(`, or `.delete(` in `src/*.rs`.
4. Compile-time egress hosts in `src/allowlist.rs`.
5. All 7 automated security and deterministic unit/integration tests pass (`cargo test`).

---

## Build & Run From Source

Requires Rust `1.80+` (`rustup` stable). No OpenSSL, Node.js, or Python required.

```bash
# Reproducible release build using pinned Cargo.lock
cargo build --release --locked

# Interactive TUI (auto-discovers top 3 active markets by 24h volume)
./target/release/vaultbook

# Explicit token IDs with $500 shadow notional
./target/release/vaultbook --token-id <TOKEN_ID_1> --token-id <TOKEN_ID_2> --shadow-size 500

# Headless live telemetry run (15s) writing to local SQLite
./target/release/vaultbook --headless-seconds 15 --db ./session_audit.sqlite
```

Optional TOML config: copy `vaultbook.example.toml` to `vaultbook.toml` and pass `--config vaultbook.toml`.

### TUI Controls
- `Tab` / `Left` / `Right` / `1-9`: Switch active market
- `s`: Persist an immediate latency + shadow snapshot to SQLite
- `q` / `Esc` / `Ctrl+C`: Exit cleanly and restore terminal state

---

## Lite vs. Pro Roadmap

VaultBook follows an open-core model. **Lite is permanently free, read-only, and dual-licensed under MIT / Apache-2.0.**

| Capability | VaultBook Lite (MIT / Apache-2.0) | VaultBook Pro Engine ($99 USDC One-Time) |
| :--- | :---: | :---: |
| Pure Rust (`#![forbid(unsafe_code)]`, `rustls`, zero npm) | Yes | Yes |
| Compile-time egress allowlist & 2-min forensic audit | Yes | Yes |
| Live CLOB V2 L2 orderbook TUI + SQLite audit trail | Yes | Yes |
| Latency (`p50`/`p95`/`p99`), heartbeat RTT & gap detector | Yes | Yes |
| Deterministic shadow / dry-run slippage simulator | Yes | Yes |
| Local EIP-712 signing (self-hosted, zero custody) | — | Planned |
| Triple-circuit redundancy (RTDS WS + REST polling + Polygon logs) | — | Planned |
| Hard drawdown, inventory, slippage & tick-size circuit-breakers | — | Planned |
| Deterministic historical SQLite replay harness | — | Planned |
| Distribution | Public GitHub (`$0`) | Solana `USDC` checkout (non-custodial) |

> Pro development is gated on community validation of Lite. Reserve early Pro access (GitHub username verification, zero payment required during validation): [VaultBook Pro Access Portal](https://franvault-crypto-gate.franvault-crypto-gate.workers.dev).

---

## Legal & Jurisdictional Disclaimer

VaultBook Lite is local-first, open-source technical telemetry and deterministic simulation software.

- **Non-Custodial & Read-Only:** Holds no funds, loads no private keys, routes no orders, and transmits no user data to third-party servers.
- **No Financial Advice or Wagering Promotion:** Nothing in this repository constitutes investment advice, trading recommendations, or promotion of betting/gambling services.
- **Jurisdictional Compliance:** Users are solely responsible for verifying that accessing Polymarket APIs is lawful in their jurisdiction. Not intended for use in restricted jurisdictions, including the United States and Chile.

---

## License

Dual-licensed under [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your option.
