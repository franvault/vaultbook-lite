/// Sensitive environment variable names that VaultBook Lite MUST NEVER read,
/// transmit, or print to logs/SQLite/TUI.
pub const FORBIDDEN_SECRET_ENV_KEYS: &[&str] = &[
    "PRIVATE_KEY",
    "ETH_PRIVATE_KEY",
    "POLY_PRIVATE_KEY",
    "POLYMARKET_PRIVATE_KEY",
    "SOLANA_KEY",
    "SOLANA_PRIVATE_KEY",
    "WALLET_KEY",
    "WALLET_SEED",
    "MNEMONIC",
    "SEED_PHRASE",
    "POLY_API_KEY",
    "POLY_API_SECRET",
    "POLY_API_PASSPHRASE",
    "API_SECRET",
    "AWS_SECRET_ACCESS_KEY",
];

/// Sanitizes diagnostic strings before writing to logs, TUI, or SQLite.
/// Strips any accidental 64-hex private key material or bearer-style tokens.
pub fn sanitize_diagnostic(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for token in input.split_whitespace() {
        if !out.is_empty() {
            out.push(' ');
        }
        if looks_like_secret(token) {
            out.push_str("[REDACTED]");
        } else {
            out.push_str(token);
        }
    }
    out
}

fn looks_like_secret(token: &str) -> bool {
    let trimmed = token.trim_matches(|c: char| c == '"' || c == '\'' || c == ',' || c == ';');
    if is_hex_secret(trimmed) {
        return true;
    }
    // Key=Value assignment matching a forbidden env key OR carrying a hex secret value
    if let Some((k, v)) = trimmed.split_once('=') {
        let upper = k.to_ascii_uppercase();
        if FORBIDDEN_SECRET_ENV_KEYS.iter().any(|&f| upper.contains(f)) {
            return true;
        }
        let val_trimmed = v.trim_matches(|c: char| c == '"' || c == '\'' || c == ',' || c == ';');
        if is_hex_secret(val_trimmed) {
            return true;
        }
    }
    false
}

fn is_hex_secret(s: &str) -> bool {
    // 0x + 64 hex chars (EVM private key / 32-byte secret)
    if let Some(hex) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        if hex.len() == 64 && hex.chars().all(|c| c.is_ascii_hexdigit()) {
            return true;
        }
    }
    // Raw 64 hex chars
    s.len() == 64 && s.chars().all(|c| c.is_ascii_hexdigit())
}
