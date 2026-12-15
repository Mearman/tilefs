# One definition of every task; CI calls these same recipes.
default: gate

fmt:
    cargo fmt --all --check

lint:
    cargo clippy --workspace --all-targets -- -D warnings

test:
    cargo nextest run --workspace

check-claims:
    python3 scripts/check_claims.py

gate: fmt lint test check-claims
