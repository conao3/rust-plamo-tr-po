# CI execution time

One cache opportunity in `.github/workflows/ci.yml`. The check job has no explicit Cargo or persistent Nix store cache. With dependencies fetched, the VM took 47.313441867 s for an empty target and 0.244720048 s for the median of nine warm runs of `cargo test --locked --offline`. The local difference is 47.068721819 s. See baseline.json for samples.

Evaluate restoring Cargo target artifacts keyed by OS, architecture, Rust toolchain, flake.lock and Cargo.lock before make check. Compare combined Clippy and test execution including cache transfer costs. Clippy already warms some artifacts. The local difference measures full target reuse on identical sources. Actual Actions savings are unmeasured. Queue time is excluded.

The Makefile runs formatting, Clippy and tests. The separate nix build verifies packaging in an isolated derivation with its own checks. Keep both paths. No explicit single-job limit, duplicate identical build or source installation of CI tools. PR concurrency cancellation and timeout-minutes are absent. These bound superseded or stuck jobs without a measured saving on completed runs.

Both action references use release tags matching actions.lock. No workflow edits. WORKFLOW_ACTIONS_LOCK_NEEDED: no
