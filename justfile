# Recipes run from the checkout root, even when invoked in a subdirectory.
set positional-arguments

# Complete local release installation; the default recipe.
build: compiler (engine "dataframe") (engine "linalg")

# Release compiler only; optional engines are not Cargo dependencies.
compiler:
    cargo build --locked --release --bins --target-dir target

# Build one engine plus the notices/metadata needed by --dist.
engine name:
    python3 -B scripts/build_native_engine.py "$1" --out target/release
    python3 -B scripts/release/package-engine.py "$1" --engine "target/release/libplenty_$1_v1.so" --out-dir target/release --local-install

# Full workspace suite, including allocation-failure tests.
test *args:
    python3 -B scripts/check_timings.py suite "$@"

# Web application client: tree rules in Node.js, then page behaviour in a headless
# Chromium-family browser with a profile of its own (PLENTY_BROWSER overrides it).
webapp-client-test:
    node --test tests/webapp/tree.test.js
    PLENTY_BROWSER_TESTS=1 node --test tests/webapp/live.browser.js
    cargo build --locked --bin plenty
    PLENTY_BROWSER_TESTS=1 node --test tests/webapp/channels.browser.js
    PLENTY_BROWSER_TESTS=1 node --test tests/webapp/chat.browser.js
    PLENTY_BROWSER_TESTS=1 node --test tests/webapp/poll.browser.js
    PLENTY_BROWSER_TESTS=1 node --test tests/webapp/members.browser.js

# Compare six compilers on 10,000 ordinary and generic functions.
compiler-benchmark harness="../compiler-benchmark":
    cd "$1" && taskset -c 0 uv run --no-project --with psutil --with prettytable \
        python ./cbench \
        --languages Plenty,Rust:rustc,Zig:zig,Go:go,C++ \
        --fc 100 --fd 100 --rc 3 --progress none --ops build,run

# All published-site checks (requires the mdBook version in book/releases.json).
docs:
    python3 -B scripts/check_links.py book/src
    python3 -B -m unittest discover -s scripts -p 'test_*.py'
    python3 -B scripts/build_docs_site.py

# Enable paragraph editing with Codex in the primary main checkout.
docs-edit port="8081": (docs-serve "127.0.0.1" port "edit")

# Serve the complete docs site and rebuild it when source files change.
docs-serve host="127.0.0.1" port="8081" mode="preview":
    #!/usr/bin/env bash
    set -eu
    if [[ "$3" == edit ]]; then
        python3 -B scripts/docs_edit_server.py --check
    fi
    python3 -B scripts/build_docs_site.py
    watchexec --postpone --watch book/src --watch book/theme --watch book/book.toml \
        --watch book/releases.json --watch website --watch logos --watch examples \
        --watch benchmarks/game --watch plenty-runtime/README.md --watch Cargo.toml \
        --watch scripts/build_docs_site.py --watch scripts/build_book.py \
        --watch scripts/render_book_charts.py --watch scripts/check_book_output.py -- python3 -B scripts/build_docs_site.py &
    watcher=$!
    trap 'kill "$watcher" 2>/dev/null || true' EXIT
    if [[ "$3" == edit ]]; then
        python3 -B scripts/docs_edit_server.py --port "$2"
    else
        live-server --poll --host "$1" --port "$2" book/site
    fi

# Steps and logs: see scripts/local_ci.sh --help. `just ci test clippy` runs two.
# Check and lint the AArch64 Linux build from this host (needs zig or aarch64-linux-gnu-gcc).
arm-lint:
    scripts/arm_lint.sh

# Every CI check this Linux host can run, continuing past failures.
ci *steps:
    scripts/local_ci.sh "$@"

# Check GitHub main and CI before forwarding arguments to cargo-release.
release *args:
    python3 -B scripts/release/release.py "$@"

# macOS and Windows release jobs still run only in CI.
# Before tagging: `just ci` plus the Docker release build, tests, and smoke tests.
release-check:
    scripts/local_ci.sh --release

# Spends API credit; not run in CI. Arguments pass through, e.g.
# `just skill-trial wordfreq --model sonnet`.
# Trial the agent skill with fresh agents; report in target/skill-trial/.
skill-trial *args: compiler
    python3 -B scripts/skill_trial.py "$@"

# Assemble the plentylang/skills repository from .agents/skills/plenty.
skill-sync out:
    python3 -B scripts/sync_agent_skill.py "$1"

# Fork integration: registry baseline versus Plenty's locked regalloc2 (offline).
fork-filetests *args:
    python3 -B scripts/check_fork_filetests.py "$@"
