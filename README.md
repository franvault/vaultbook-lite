# VaultBook Lite

**Pure-Rust, zero-npm, read-only Polymarket CLOB V2 orderbook watcher, latency monitor, and deterministic shadow/dry-run simulator with compile-time egress host allowlisting.**

[![License: MIT OR Apache-2.0](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg)](#license)
[![Rust](https://img.shields.io/badge/rust-1.80%2B-orange.svg)](https://www.rust-lang.org/)
[![Zero Keys](https://img.shields.io/badge/keys-none%20%28read--only%29-brightgreen.svg)](#verify-zero-exfiltration-in-2-minutes)

---

## Why VaultBook Exists (The 2026 Polymarket Bot Supply-Chain Crisis)

In 2026, technical traders interacting with Polymarket's CLOB faced a wave of credential-stealing malware distributed through Node/npm packages and compromised GitHub repositories:

| Threat Vector (2026) | Root Cause | VaultBook Lite Architecture |
| :--- | :--- | :--- |
| **`MAL-2026-4216` (9 malicious npm packages)** | Transitive npm postinstall scripts exfiltrating `.env` and EVM/Solana private keys to attacker C2 endpoints. | **0% Node / 0% npm / 0% Python.** No `package.json`, no `build.rs`, no install hooks. |
| **Compromised `dev-protocol` org** | Trusted maintainer takeover pushing obfuscated JS payloads in minor version bumps. | **Pinned `Cargo.lock` + reproducible local compilation** from ~900 lines of readable Rust. |
| **`polymarket-kit` drainer clones** | Closed binaries or bloated wrappers requesting `PRIVATE_KEY` upfront before you can even inspect market data. | **Read-only by construction.** Zero key loading, zero signing code, zero HTTP `POST`/`PUT`/`DELETE` calls. |

VaultBook Lite gives quantitative and systems engineers a clean, auditable, low-overhead terminal baseline that connects directly to Polymarket's public CLOB V2 feeds using `rustls` (no OpenSSL dependency headaches on Windows/Linux) and persists local SQLite telemetry for post-session analysis.

---

## Core Capabilities (Lite — Open Source)

- **Live Polymarket CLOB V2 Ingestion:** Auto-discovers top active markets via Gamma API (or subscribes to explicit `--token-id` values), pulls initial L2 REST snapshots, and streams live `book`, `price_change`, `last_trade_price`, and `tick_size_change` deltas over WSS with mandatory 10-second `PING`/`PONG` heartbeat and exponential backoff reconnection.
- **Deterministic Fixed-Point Orderbook:** Reconstructs L2 depth using integer micro-dollar price ticks (`1_000_000 = $1.00`) in a `BTreeMap` — immune to unsorted wire frames and floating-point key drift.
- **High-Density Terminal UI (`ratatui`):** Real-time L2 book with depth bars, spread (absolute + bps), rolling `p50`/`p95`/`p99` message latency, reconnect counters, feed-gap/silence alerting, and instant market switching (`Tab` / `1-9`).
- **Deterministic Shadow / Dry-Run Simulator:** Walks live L2 liquidity for a configurable notional size (e.g. `$250` USDC) to compute exact VWAP fill price, adverse slippage in bps vs. mid, and consumed levels — without touching keys or submitting orders.
- **Local SQLite Audit Trail (`rusqlite` bundled, WAL mode):** Logs latency snapshots, connection/gap events, and shadow simulations to a local `.sqlite` file for reproducible offline inspection.
- **Compile-Time Egress Host Allowlist:** Every outbound HTTP and WebSocket call passes through `src/allowlist.rs`. HTTP redirects are disabled (`Policy::none()`). Only 4 official read-only Polymarket hosts are permitted:
  - `https://clob.polymarket.com`
  - `https://gamma-api.polymarket.com`
  - `wss://ws-subscriptions-clob.polymarket.com`
  - `wss://ws-live-data.polymarket.com`

---

## Verify Zero-Exfiltration in 2 Minutes

Do not trust claims — verify the source tree locally before running a single binary:

### Windows (PowerShell)
```powershell
git clone https://github.com/FranVault/vaultbook-lite.git
cd vaultbook-lite
powershell -ExecutionPolicy Bypass -File .\scripts\audit.ps1
```

### Linux / macOS
```bash
git clone https://github.com/FranVault/vaultbook-lite.git
cd vaultbook-lite
chmod +x ./scripts/audit.sh
./scripts/audit.sh
```

### What the Automated Forensic Audit Verifies
1. **Zero non-Rust / hook artifacts:** Confirms zero `.js`, `.ts`, `.py`, `package.json`, or `build.rs` files exist anywhere in the repo.
2. **Dependency graph transparency:** Verifies pinned `Cargo.lock`, runs `cargo tree --duplicates`, and runs `cargo audit` if installed.
3. **Static source scan (`src/*.rs`):** Proves zero occurrences of `std::env::var`, `std::env::vars`, `dotenv`, `Command::new`, `.post(`, `.put(`, `.delete(`, or signing primitives.
4. **Compile-time egress allowlist:** Prints the exact hardcoded Polymarket read-only hosts in `src/allowlist.rs`.
5. **Automated security & deterministic test suite (`cargo test`):**
   - Rejects exfiltration domains, subdomain spoofs (`clob.polymarket.com.evil.com`), raw IP addresses, plaintext `http://`/`ws://`, non-443 ports, and URL credentials.
   - Verifies `SafeHttpClient` blocks unauthorized hosts before any socket I/O occurs.
   - Verifies log/SQLite redaction of 64-hex private key patterns.
   - Verifies exact L2 orderbook reconstruction, shadow VWAP/slippage math, and `p50`/`p95`/`p99` latency percentiles.

---

## Quick Start (Build From Source)

Requires Rust `1.80+` (`rustup` stable). No Node.js, no Python, no OpenSSL system libraries required.

```bash
# 1. Compile optimized release binary locally
cargo build --release

# 2. Launch interactive TUI auto-discovering top 3 liquid markets
./target/release/vaultbook

# 3. Or target explicit token IDs with custom shadow notional ($500)
./target/release/vaultbook --token-id <TOKEN_ID_1> --token-id <TOKEN_ID_2> --shadow-size 500

# 4. Or run a 20-second headless live telemetry check (CI / scripting)
./target/release/vaultbook --headless-seconds 20 --db ./session_audit.sqlite
```

You can also copy `vaultbook.example.toml` to `vaultbook.toml` and pass `--config vaultbook.toml`.

### TUI Controls
- `Tab` / `Left` / `Right` / `1-9`: Switch active market
- `s`: Persist an immediate shadow + latency snapshot to SQLite
- `q` / `Esc` / `Ctrl+C`: Exit cleanly and restore terminal

---

## Edition Comparison: Lite vs. Pro Execution Engine

VaultBook follows a transparent open-core model. **Lite is permanently free, dual-licensed MIT/Apache-2.0, and strictly read-only.**

| Capability | VaultBook Lite (Free / Open Source) | VaultBook Pro Execution Engine ($99 USDC One-Time) |
| :--- | :---: | :---: |
| **License** | MIT / Apache-2.0 | Source-available single-operator commercial license |
| **Stack** | 100% Pure Rust (`rustls`, zero npm/Python) | 100% Pure Rust (`rustls`, zero npm/Python) |
| **Compile-time Egress Allowlist & Forensic Audit** | Included | Included |
| **CLOB V2 L2 Orderbook + TUI Watcher + SQLite Audit** | Included | Included |
| **Latency (`p50`/`p95`/`p99`) & Feed-Gap Detector** | Included | Included |
| **Deterministic Shadow / Dry-Run Simulator** | Included | Included |
| **Local EIP-712 Order Signing (Self-Hosted, Zero Custody)** | — | Included |
| **Triple-Circuit Redundancy (RTDS WS + REST Polling + Polygon On-Chain Logs)** | — | Included |
| **Hard Drawdown & Inventory Circuit-Breakers** | — | Included |
| **Pre-Trade Slippage & Tick-Size Guards** | — | Included |
| **Deterministic Historical SQLite Replay Harness** | — | Included |
| **Payment Rail** | $0 | **$99 USDC one-time via Solana** (non-custodial checkout) |

> **VaultBook Pro Status:** Currently gated behind community demand validation. Crypto checkout portal (`USDC` on Solana, automated GitHub private repo access): **`https://pay.franvault.dev/vaultbook-pro`** *(placeholder — opens after Lite benchmark window)*.

---

## Legal & Jurisdictional Disclaimer

VaultBook Lite is local-first, open-source technical telemetry, orderbook visualization, and deterministic simulation software.

- **Non-Custodial & Read-Only:** VaultBook Lite does not hold funds, route orders, custody keys, or transmit user data to any third-party server.
- **No Financial Advice / No Wagering Promotion:** Nothing in this repository constitutes investment advice, trading recommendations, or solicitation/promotion of betting or gambling services.
- **Jurisdictional Compliance:** Users are solely responsible for determining whether accessing Polymarket APIs or prediction market infrastructure is lawful in their jurisdiction. This software is **not intended for use in restricted jurisdictions, including but not limited to the United States and Chile**.

---

## License

Dual-licensed under either of:
- [MIT License](LICENSE-MIT)
- [Apache License, Version 2.0](LICENSE-APACHE)

at your option. Built by **FranVault**.
