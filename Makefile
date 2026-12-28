.PHONY: check fmt clippy test scripts

# Everything the basic CI job runs.
check: fmt clippy test scripts

fmt:
	cargo fmt --all --check

clippy:
	cargo clippy --workspace --all-targets -- -D warnings

test:
	cargo test --workspace

scripts:
	@set -e; for test in scripts/*-test.sh; do echo "== $$test"; "$$test"; done
