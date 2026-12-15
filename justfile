# One definition of every task; CI calls these same recipes. Tasks are memoised on their inputs
# (scripts/memo.py), so a rerun with no change executes nothing.
rust := "'crates/**/*.rs' 'crates/**/Cargo.toml' Cargo.toml"

default: gate

fmt:
    python3 scripts/memo.py fmt {{rust}} -- cargo fmt --all --check

lint:
    python3 scripts/memo.py lint {{rust}} -- cargo clippy --locked --workspace --all-targets -- -D warnings

test:
    python3 scripts/memo.py test {{rust}} -- cargo nextest run --locked --workspace

check-claims:
    python3 scripts/check_claims.py

# Proves the memoisation: with nothing changed, fmt, lint and test must all skip and the build must
# find every compile unit fresh.
check-manifests:
    python3 scripts/check_manifests.py

check-memo:
    MEMO_REQUIRE_SKIP=1 just fmt lint test
    python3 scripts/check_compiled.py

gate: fmt lint test check-claims check-manifests check-memo
