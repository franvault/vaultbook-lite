# Security Policy & Threat Model (`vaultbook-lite`)

VaultBook Lite is intentionally scoped as a **read-only, zero-key, local-first** Polymarket CLOB V2 telemetry and shadow simulation tool. Security claims are backed by automated checks in [`tests/forensic_security.rs`](tests/forensic_security.rs) and [`scripts/audit.sh`](scripts/audit.sh) / [`scripts/audit.ps1`](scripts/audit.ps1).

---

## 1. Threat Model: What VaultBook Lite Mitigates

| Threat Class | Architectural Control | Verification |
| :--- | :--- | :--- |
| **npm / Python postinstall drainers** (`MAL-2026-4216`, `dev-protocol`) | Zero Node/npm, zero Python, zero `build.rs` in the crate. Pinned `Cargo.lock`. | `scripts/audit.sh` step 1 & 2 |
| **Silent egress to attacker C2 / webhooks** | Compile-time host allowlist (`src/allowlist.rs`) restricted to 4 official read-only Polymarket hosts. HTTPS/WSS on port 443 only; IP literals, subdomain spoofs, and URL credentials rejected before socket I/O. HTTP redirects disabled (`reqwest::redirect::Policy::none()`). | `tests/forensic_security.rs` |
| **Environment / `.env` key harvesting** | No `std::env::var`, `std::env::vars`, `dotenv`, or shell execution (`Command::new`) anywhere in `src/`. No HTTP write verbs (`.post(`, `.put(`, `.delete(`). | Static source scan in `cargo test` |
| **Accidental secret leakage in local logs** | `src/hygiene.rs` redacts 64-hex private key material and `KEY=VALUE` secret assignments before writing to SQLite or diagnostics. | `runtime_hygiene_redacts_secrets_and_never_reads_env_canaries` |
| **Memory-safety bugs in application code** | `#![forbid(unsafe_code)]` enforced at both crate roots (`src/lib.rs`, `src/main.rs`). | Static crate-root test + compiler |

---

## 2. Explicit Non-Goals & Trust Boundaries (What Lite Does NOT Mitigate)

Security engineering requires stating boundaries plainly:

1. **Compromised Host / OS:** If your machine already runs a keylogger, infostealer, or compromised browser extension, running a clean Rust binary does not protect keys stored elsewhere on disk.
2. **Transitive Native Dependencies:** While `vaultbook-lite` itself forbids `unsafe`, two audited transitive crates compile C/assembly code: `libsqlite3-sys` (bundled SQLite) and `ring` (TLS cryptography via `rustls`). All versions are pinned in `Cargo.lock` and inspectable via `cargo tree` / `cargo audit`.
3. **Untrusted Pre-Built Binaries:** Never trust third-party redistributed binaries. Always audit the source tree and build locally with `cargo build --release --locked`.
4. **Local Clock Skew:** One-way message latency (`local_now_ms - server_ts_ms`) depends on your host NTP synchronization. Negative skew is clamped to `0.0 ms`; use the 10-second `PING`/`PONG` RTT metric for clock-independent transport latency.

---

## 3. Reporting a Vulnerability

If you find a bypass in the egress allowlist, a parsing panic on malformed Polymarket frames, or a dependency vulnerability:

- Open a **GitHub Security Advisory** on `franvault/vaultbook-lite`, or
- Email `vaultfran@gmail.com` with reproduction steps.

Do not open public issues for exploitable security bugs before a fix is available.
