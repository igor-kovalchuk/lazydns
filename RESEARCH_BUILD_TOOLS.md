# Build Tool Research: Replacing Makefile + Bash

Date: 2026-03-14

## Current State

lazydns uses a GNU Makefile (18 targets) + 6 bash scripts to orchestrate:
- Cargo builds (debug, release, minimal profiles)
- Cross-compilation via `cross` (12 platform targets)
- WebUI build (npm ci + vite)
- Docker image assembly (docker build + docker save)
- Integration tests (docker compose with 3 containers)
- Linting, formatting, coverage, docs, man pages

The goal: replace this with something that has a real dependency graph, conditions, caching, and isn't bash.

## Candidates

### 1. just (Command Runner)

**What it is:** A Makefile replacement with cleaner syntax. Written in Rust. 39k GitHub stars.

**How it works:** `justfile` with recipes (commands). No dependency tracking, no caching — purely a command runner.

```just
# Example
build profile='release':
    cargo build --profile {{profile}}

routeros arch='arm64': (webui)
    cross build --target aarch64-unknown-linux-musl --profile minimal --all-features
    docker build -t lazydns:routeros-{{arch}} routeros/
    docker save lazydns:routeros-{{arch}} > routeros/lazydns-routeros-{{arch}}.tar

webui:
    cd webui && npm ci --silent && npm run build
```

**Strengths:** Dead simple. Arguments, variables, `[doc]` comments, `.env` loading, `[confirm]` prompts, `choose` subcommand. Cross-platform. Installs via `brew install just`. Very popular in Rust ecosystem.

**Weaknesses:** No dependency graph (recipes are just commands). No caching or skip-if-up-to-date. No conditions. No parallel execution (`-j`). Still shell commands underneath. Solves syntax problems, not architectural ones.

**Verdict:** Better Makefile syntax, but same model. Not a Gradle equivalent.

### 2. cargo-make (Task Runner)

**What it is:** TOML-based task runner with dependency DAG, conditions, profiles, workspace support. Rust-native.

```toml
# Example Makefile.toml
[tasks.webui]
condition = { files_not_exist = ["webui/dist/index.html"] }
cwd = "webui"
script = ["npm ci --silent", "npm run build"]

[tasks.cross-arm64]
dependencies = ["webui"]
env = { "DOCKER_HOST" = "unix://${HOME}/.docker/run/docker.sock" }
command = "cross"
args = ["build", "--target", "aarch64-unknown-linux-musl", "--profile", "minimal", "--all-features"]

[tasks.routeros-arm64]
dependencies = ["cross-arm64"]
script = '''
cp target/aarch64-unknown-linux-musl/minimal/lazydns routeros/lazydns
docker build -t lazydns:routeros-arm64 routeros/
docker save lazydns:routeros-arm64 > routeros/lazydns-routeros-arm64.tar
rm routeros/lazydns
'''
```

**Strengths:** Task dependencies (DAG). Platform conditions (`[tasks.foo.linux]`). Profiles (`--profile production`). Environment scoping. `install_crate` auto-installs tools. Workspace-aware. Watch mode. 200+ predefined tasks. Inline Rust/shell/Python scripts. Single TOML file replaces Makefile + all bash scripts.

**Weaknesses:** TOML is verbose for complex logic. Single maintainer (sagiegurari). No incremental/content-addressed caching (only condition-based skip). Still calls shell commands for non-cargo tasks.

**Verdict:** Closest to Gradle for Rust. Real dependency graph, conditional execution, profiles. Practical for our project size.

### 3. cargo-xtask (Build Tasks in Rust)

**What it is:** Pattern (not a tool). Add an `xtask` crate to the workspace, write build automation in Rust.

```rust
// xtask/src/main.rs
fn main() {
    match std::env::args().nth(1).as_deref() {
        Some("routeros") => routeros::build(),
        Some("test-docker") => testing::docker_integration(),
        _ => eprintln!("Usage: cargo xtask <task>"),
    }
}
```

**Strengths:** Type-safe, testable, cross-platform. Full Rust ecosystem available (clap for CLI, tokio for async, fs_err). No external tools. Used by rust-analyzer, Cargo itself.

**Weaknesses:** Boilerplate heavy. Build tasks compile as Rust — slower iteration. No built-in DAG/caching (you implement it). Can't share between projects. Not a standard — every project's xtask is different.

**Verdict:** Best for projects with complex custom logic. Overkill for our use case (most tasks are just calling cross/docker/npm).

### 4. Bazel (Build System)

**What it is:** Google's polyglot build system. Starlark configuration language. Hermetic, cached, incremental. `rules_rust` for Rust support.

```starlark
# BUILD.bazel
load("@rules_rust//rust:defs.bzl", "rust_binary")

rust_binary(
    name = "lazydns",
    srcs = glob(["src/**/*.rs"]),
    deps = ["//lazydns-macros"],
    crate_features = ["full"],
)
```

**Strengths:** Content-addressed caching. Remote execution. Hermetic builds. Excellent for polyglot monorepos. Incremental rebuilds. Parallel by default. Scales to massive codebases (Google, Meta-scale).

**Weaknesses:** Steep learning curve (Starlark language). Replaces Cargo.toml with BUILD files — duplicates dependency declarations. `crate_universe` bridges crates.io but adds complexity. `build.rs` scripts need manual conversion. Overkill for single-crate projects. Heavy tooling (bazelisk, external caches). Community consensus: "if you use Bazel without needing it, it's going to be painful."

**Verdict:** Wrong scale. lazydns is a single workspace with 2 crates. Bazel shines at 100+ crates in a monorepo. The migration cost far exceeds the benefit.

### 5. Meson (Build System)

**What it is:** Fast, user-friendly build system. Python-based. Declarative. Popular in C/C++/GNOME ecosystem, with growing Rust support.

```meson
# meson.build
project('lazydns', 'rust', version: '0.3.14')
executable('lazydns', 'src/main.rs')
```

**Strengths:** Clean syntax. Fast configuration. Cross-compilation via cross files. Mixed-language support (Rust + C). Generates Ninja build files.

**Weaknesses:** Rust support is second-class — can build Rust library crates from Cargo.toml but your own crates must use Meson build functions. `build.rs` scripts need manual conversion to Meson. Doesn't integrate with crates.io natively. Doesn't understand Cargo workspaces well. Essentially requires maintaining two build systems (Cargo for Rust deps + Meson for orchestration). Mixed Rust targets only since Meson 1.9.0.

**Verdict:** Great for C/C++ projects adding Rust components. Wrong direction for a pure Rust project — we'd be fighting Cargo rather than working with it.

### 6. Buck2 (Build System)

**What it is:** Meta's next-gen build system. Written in Rust. Starlark config. Successor to Buck.

**Strengths:** Written in Rust (fast). No phases (unlike Bazel). Content-addressed caching. Remote execution. Highly parallel. Modular architecture.

**Weaknesses:** Meta-centric ecosystem. Less community adoption than Bazel. Starlark learning curve. Same monorepo-scale problem as Bazel. Rust rules less mature than rules_rust. Documentation is thin.

**Verdict:** Interesting technology, same scale mismatch as Bazel. Even less community support.

### 7. Dagger (CI Engine)

**What it is:** Programmable CI/CD engine by Docker creators. TypeScript/Go/Python/Rust SDKs. Containerized execution.

**Strengths:** Real programming language for pipeline logic. Content-addressed caching. Runs identically local and in CI. Container-native. Auto-parallelization.

**Weaknesses:** Requires Docker daemon always. Heavy runtime. SDK adds dependency. Overkill for local dev builds. Rust SDK is community-maintained.

**Verdict:** Excellent for CI pipelines, too heavy for local development builds.

## Comparison Table

| Criterion | just | cargo-make | xtask | Bazel | Meson | Buck2 | Dagger |
|---|---|---|---|---|---|---|---|
| **Config format** | justfile | TOML | Rust code | Starlark | meson.build | Starlark | TS/Go/Py/Rust |
| **Dependency graph** | No | Yes | Manual | Yes | Yes | Yes | Yes |
| **Caching** | No | Conditions | Manual | Content-addressed | Ninja | Content-addressed | Content-addressed |
| **Cross-platform** | Yes | Yes | Yes | Yes | Yes | Yes | Container |
| **Profiles/variants** | No | Yes | Manual | Yes | Yes | Yes | No |
| **Cargo integration** | N/A | Native | Native | crate_universe | Partial | Partial | Module |
| **npm/Docker/shell** | Shell | Script blocks | std::process | Rules | Custom targets | Rules | SDK calls |
| **Install** | `brew` | `cargo install` | Workspace crate | bazelisk | pip/brew | buck2 | brew |
| **Learning curve** | 5 min | 30 min | 1 hour | Days | Hours | Days | Hours |
| **Setup overhead** | 1 file | 1 file | Crate + config | BUILD files per dir | meson.build + cross files | BUCK files per dir | dagger.json + SDK |
| **Community (Rust)** | Very high | Good | Good | Niche | Niche | Very niche | Low |
| **Maintenance** | casey (active) | sagiegurari (active) | N/A (pattern) | Google | GNOME/freedesktop | Meta | Dagger Inc |
| **Right for lazydns?** | OK | **Best fit** | Overkill | Way overkill | Wrong ecosystem | Way overkill | Overkill |

## Recommendation: cargo-make

**Why cargo-make wins for lazydns:**

1. **Single file** replaces Makefile (18 targets) + 6 bash scripts
2. **Task dependencies** — `routeros-arm64` depends on `webui` depends on `npm-install`
3. **Conditions** — skip webui build if `webui/dist` exists, skip cross if binary is fresh
4. **Profiles** — `cargo make --profile routeros` vs `cargo make --profile dev`
5. **Cargo-native** — understands workspaces, toolchains, features
6. **Cross-platform** — no bash required (though it can run bash)
7. **200+ predefined tasks** — `cargo make build`, `cargo make test`, `cargo make clippy` work out of the box
8. **One install** — `cargo install cargo-make`, then `cargo make <task>` everywhere

**Why not Bazel/Meson/Buck2:** These are build *systems* that replace Cargo. lazydns is a Cargo project — we want to orchestrate around Cargo, not replace it. The migration cost would be enormous for zero practical benefit at our scale.

**Why not just:** It's a nicer Makefile but doesn't solve the real problem (no DAG, no conditions, no profiles). We'd still have bash scripts for complex tasks.

**Why not xtask:** Writing cross-compile + npm + docker orchestration in Rust is more code than the TOML equivalent, and slower to iterate on.
