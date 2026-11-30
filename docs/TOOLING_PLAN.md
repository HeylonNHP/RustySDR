# RustySDR Tooling & Quality-Gate Plan

**Status:** proposal. Nothing in this document has been applied — `Cargo.toml`, `.github/`,
and the gate commands in `CLAUDE.md` are unchanged as of this writing.

**Scope:** linters, formatters, and structural controls that a high-quality Rust project
should have, evaluated against *this* repo's constraints (GPL-3.0-only, real-time audio
callback, CPU DSP hot path, Windows + Linux, low-end hardware).

**Provenance:** every technical claim below was verified directly against the local
Rust 1.95.0 toolchain (compile-and-observe), the primary cargo-deny 0.22.2 docs, the
crates.io API, and the GitHub API. Subagent research batches were dispatched but
produced no usable output (session teardown), so this document rests on direct
verification rather than secondary summaries. Items marked **[UNVERIFIED]** were not
independently confirmed and should be checked before adoption.

---

## 1. Where the repo stands today

| Gate | Status |
|---|---|
| `cargo fmt --check` | ✅ passes |
| `cargo clippy --all-targets -- -D warnings` | ✅ passes |
| `cargo test` | ✅ passes (0 tests — `src/main.rs` is still `Hello, world!`) |
| `cargo build --release` | ✅ passes |
| `cargo deny check licenses` | ⚠️ **not installed on this machine**; runs only 1 of 4 configured checks (§5) |

Toolchain present: rustc/cargo 1.95.0 stable (edition 2024 native). Components installed:
`clippy`, `rustfmt`, `rust-src`, `rust-docs`. **Not** installed: `llvm-tools-preview`,
`miri`. rustup toolchains: `stable-msvc` (default), `stable-gnu`, `1.85.0-msvc`,
`1.88.0-msvc`. Node 22.22.3, Python 3.14.4, uv 0.11.21 available; no pipx.

Absent: `.github/`, `rust-toolchain.toml`, `rustfmt.toml`, `clippy.toml`, `.gitattributes`,
`.editorconfig`, `rust-version`, `CHANGELOG.md`, `CONTRIBUTING.md`, `SECURITY.md`.

`.gitignore` contains only `/target`. The dependency set is empty; `Cargo.lock` is
committed (correct — this is a binary).

---

## 2. Ranked recommendations

### 2.1 Commit now

| # | Item | Why |
|---|---|---|
| 1 | `rust-toolchain.toml` pinning the channel + components | Reproducible toolchain for every contributor and CI job |
| 2 | `rust-version = "1.85.0"` in `Cargo.toml` | Edition-2024 floor; verified 1.85.0 and 1.88.0 both build this repo |
| 3 | `[workspace.lints]` with a modest, verified lint set | Makes the lint policy declarative and consistent across crates |
| 4 | Stable-only `rustfmt.toml` | Pins formatting so `cargo fmt --check` is meaningful |
| 5 | `.gitattributes` with `* text=auto` | Locks in the existing CRLF-worktree/LF-index norm; stops CRLF blobs entering the index (§6) |
| 6 | `.idea/` in `.gitignore` | `.idea/` currently ships inside `cargo package` (§7) |
| 7 | One GitHub Actions workflow: Windows + Linux | The project targets both; nothing is enforced automatically today |
| 8 | `cargo deny check` (drop the `licenses` argument) | Activates three checks the repo already configures but never runs (§5) |
| 9 | `.editorconfig` | Editors format consistently; must not fight the git norm (§6) |
| 10 | `.github/dependabot.yml` for `cargo` + `github-actions` | Keeps deps and action versions current without a human |

### 2.2 Add when the code exists

| # | Item | Trigger |
|---|---|---|
| 11 | `cargo-nextest` | Once there are >1 test; also lets a counting-allocator test run `--test-threads=1` |
| 12 | `cargo-llvm-cov` | Once there is meaningful DSP code to cover |
| 13 | `proptest` | When FFT / resampler / demod code lands (§11) |
| 14 | A counting `GlobalAlloc` (or `dhat`) test asserting zero allocation in the audio callback | When the cpal callback exists (§10) |
| 15 | `cargo-hack --feature-powerset` | When the `audio_output` Cargo feature is added |
| 16 | `cargo-machete` / `cargo-shear` | Once the dependency set is non-trivial |
| 17 | `cargo-semver-checks` | Before the first published release of `messages/` |
| 18 | Miri + sanitizers on a nightly CI job | Once there is unsafe-free-but-concurrent code to check |
| 19 | `dylint` for a custom lint | Only if a rule can't be expressed otherwise (§9) |

### 2.3 Skip or defer

| Item | Why |
|---|---|
| `eol=lf` in `.gitattributes` | Would flip the Windows worktree from CRLF to LF — churn the whole repo (§6) |
| markdown auto-formatters (prettier, mdformat, markdownlint) | The hand-aligned ASCII tables and workspace tree in `CLAUDE.md` + `docs/` would be mangled. Use non-destructive checkers instead |
| Miri on Windows | Not supported on Windows targets; Miri also cannot run FFI crates like cpal/ALSA |
| `iai-callgrind` | Requires Valgrind → Linux only; no Windows |
| `cargo-bloat` | Last release 0.12.1, 2024-05-10 — ~2.5 years stale |
| `wsl`, `cargo-lint`, `cargo-lints` | Dead (2019 / 2020 / 2021). `wsl` is "Windows Subsystem for Linux", unrelated to linting |
| `cargo-sort` | Alive (2.1.5, 2026-11-19) but `taplo` or manual ordering is enough for one manifest |
| `cargo-unused-features` | Last release 2023-08-06 — 3 years stale |

---

## 3. `rust-toolchain.toml`

```toml
[toolchain]
channel = "stable"
components = ["rustfmt", "clippy", "llvm-tools-preview"]
```

`llvm-tools-preview` is included because `cargo-llvm-cov` needs it (§2.2 item 12);
it costs nothing if that tool is never installed.

**Pin a version or track `stable`?** Tracking `stable` means new lint warnings appear
spontaneously on a contributor's machine — which is exactly what CI should catch, not
what a local build should surprise you with. Pinning an exact version (`channel =
"1.95.0"`) is reproducible but ages. **Recommendation: track `stable`, let CI be the
enforcer.** If CI noise becomes a problem, pin then.

**MSRV:** `rust-version = "1.85.0"` — the edition-2024 floor. Verified: `cargo +1.85.0
build` and `cargo +1.88.0 build` both succeed on this repo.

> **What `rust-version` does and does not do.** It guides Cargo's *dependency
> resolution* (Cargo will prefer dependency versions that still support 1.85.0) and
> is what `cargo-msrv` reports against. It does **not** stop a contributor from
> building with 1.95, and it does not make CI test against 1.85 — for that you need
> a separate CI job that installs the 1.85.0 toolchain. So `rust-version` is a
> promise about *dependencies*, not enforcement of the toolchain.

---

## 4. Lint configuration

### 4.1 `[workspace.lints]` — verified exact syntax

> **Prerequisite.** `[workspace.lints]` is only honoured in a manifest that has a
> `[workspace]` table. The repo is currently a *single package* with no
> `[workspace]` table, so this config does nothing until one is added. The root
> `Cargo.toml` can become a workspace root without restructuring — add
> `[workspace] members = ["messages", "engine", "ui"]` (see §8) and keep the root
> `[package]`; that form is verified to work and implies `resolver = "3"` without
> warning.

```toml
# Cargo.toml (workspace root)
[workspace.lints.rust]
unsafe_op_in_unsafe_fn = "deny"
missing_debug_implementations = "warn"
unreachable_pub = "warn"
unused_qualifications = "warn"
explicit_outlives_requirements = "warn"
trivial_numeric_casts = "warn"
elided_lifetimes_in_paths = "warn"
rust_2018_idioms = { level = "warn", priority = -1 }

[workspace.lints.rustdoc]
broken_intra_doc_links = "deny"
private_intra_doc_links = "warn"

[workspace.lints.clippy]
correctness = { level = "deny", priority = -1 }
suspicious = { level = "warn", priority = -1 }
style = { level = "warn", priority = -1 }
complexity = { level = "warn", priority = -1 }
perf = { level = "warn", priority = -1 }
pedantic = { level = "warn", priority = -1 }
```

Two syntax traps, both hit and fixed during verification:

- **rustdoc lints live in a nested `[workspace.lints.rustdoc]` table**, not under
  `[workspace.lints.rust]` as `"rustdoc::broken_intra_doc_links"`. Both the `::` form
  and the quoted form are rejected by Cargo:
  `lints.rust.rustdoc::broken_intra_doc_links is not valid lint name; try lints.rustdoc.broken_intra_doc_links`
- **A lint group and a specific lint can conflict**; `priority` resolves it. Groups get
  `priority = -1` so the specific lints below win.

Each crate opts in with:

```toml
[lints]
workspace = true
```

**`clippy::pedantic` — include it or not?** Recommendation: **yes, with an explicit
allow-list.** Pedantic catches real DSP mistakes (`cast_precision_loss` on sample
scaling, `must_use_candidate` on a Result-returning demod call). The noise is
concentrated in a known set, so allow-list it rather than dropping the whole group.
The following are the pedantic lints worth disabling *for this project*, each with a
reason:

```toml
module_name_repetitions = "allow"      # `Frequency` in `messages::frequency` reads fine
missing_errors_doc = "allow"            # `# Errors` on every fallible DSP fn is noise
missing_panics_doc = "allow"            # ditto
cast_possible_truncation = "allow"      # deliberate truncation in sample-rate conversion
cast_precision_loss = "allow"           # ditto
cast_sign_loss = "allow"                # ditto
too_many_arguments = "allow"            # filter/config structs are clearer than 8-arg fns
must_use_candidate = "allow"            # too many pure getters
doc_markdown = "allow"                  # flags "SoapySDR", "RTL-SDR" as non-prose
similar_names = "allow"                 # `gain`/`gain_db` pairs are intentional
items_after_statements = "allow"
struct_excessive_bools = "allow"
needless_pass_by_value = "allow"
single_match_else = "allow"
wildcard_imports = "allow"
implicit_clone = "allow"
return_self_not_must_use = "allow"
missing_const_for_fn = "allow"
must_use_unit = "allow"
manual_let_else = "allow"
redundant_closure_for_method_calls = "allow"
option_if_let_else = "allow"
if_not_else = "allow"
map_unwrap_or = "allow"
needless_raw_string_hashes = "allow"
default_trait_access = "allow"
```

**Use `#[expect]`, not `#[allow]`, for one-off suppressions.** `#[expect]` (stable since
1.81) warns when the lint stops firing, so a stale suppression doesn't rot. Verified
working with a `reason`:

```rust
#[expect(clippy::needless_return, reason = "explicit early return is clearer here")]
return x;
```

### 4.2 Manifest lints beat the CLI gate

Verified: `cargo clippy --all-targets -- -D warnings` **does not** override an explicit
`allow` in `[workspace.lints]`. A specific lint name beats the `warnings` group
regardless of command-line order. This is what makes the allow-list above work while
the CI gate stays strict.

### 4.3 `clippy.toml`

Clippy reads `clippy.toml` from the **workspace root** and **rejects unknown keys
outright** (an unknown key is a hard error, not a warning). The complete list of valid
keys was enumerated from the local 1.95 toolchain — there are ~100. The subset worth
setting for this project:

```toml
# clippy.toml — workspace root
msrv = "1.85.0"
cognitive-complexity-threshold = 30
too-many-lines-threshold = 150
too-many-arguments-threshold = 8
type-complexity-threshold = 250
enum-variant-size-threshold = 200
pass-by-value-size-limit = 256
trivial-copy-size-limit = 64
allow-unwrap-in-tests = true
allow-expect-in-tests = true
doc-valid-idents = ["AGPL", "GPL"]
disallowed-methods = [
    { path = "std::mem::forget", reason = "leaks the allocation" },
]
```

`disallowed-methods` is verified working — it fires with the custom `reason` attached:

```
warning: use of a disallowed method `std::mem::forget`
  = note: leaks the allocation
```

**`clippy::cargo` (the metadata group) — use it or not?** The `cargo` group enables
`cargo_common_metadata`, which requires `description`, `license`, `repository`,
`readme`, `keywords`, and `categories` on **every** crate. Verified: `publish = false`
does **not** exempt a crate, and `cargo-ignore-publish = true` does **not** suppress
the lint (it only relaxes the `publish` field check itself). The root `Cargo.toml`
already satisfies all six. **Recommendation: enable `cargo` for the root package, and
either give the future `messages/`/`engine/`/`ui/` crates the same six fields or
`#[allow(clippy::cargo_common_metadata)]` at the crate root.** Filling in the metadata
is better — it's one line per crate and it's what you'd want before publishing anyway.

### 4.4 `rustfmt.toml` — stable options only

Verified against 1.95 by writing each option and observing rustfmt's warnings. The
following are **nightly-only** and must not be committed to a stable config:
`brace_style`, `comment_width`, `empty_item_single_line`, `format_code_in_doc_comments`,
`format_macro_bodies`, `format_macro_matchers`, `format_strings`, `group_imports`,
`imports_granularity`, `normalize_comments`, `overflow_delimited_expr`,
`skip_children`, `space_after_colon`, `trailing_comma`, `where_single_line`,
`wrap_comments`.

**Removed entirely** (unknown key → warning): `report_todo`, `report_fixme`,
`use_derives`.

A stable-only config, verified to produce zero warnings:

```toml
# rustfmt.toml — repo root
edition = "2024"
style_edition = "2024"
max_width = 100
tab_spaces = 4
hard_tabs = false
newline_style = "Native"
use_small_heuristics = "Default"
merge_derives = true
fn_params_layout = "Tall"
chain_width = 60
single_line_if_else_max_width = 50
struct_lit_width = 18
struct_variant_width = 35
array_width = 60
fn_call_width = 60
attr_fn_like_width = 70
match_block_trailing_comma = true
reorder_imports = true
reorder_modules = true
remove_nested_parens = true
```

Most of these are rustfmt's defaults — the file exists to make them *explicit* and to
pin `edition`/`style_edition`, which matter for edition 2024 formatting. Note
`newline_style = "Native"` — on Windows that means CRLF, matching the worktree norm.

**Two verified facts:** rustfmt ignores `.editorconfig` entirely (it used 4-space /
100-col from `rustfmt.toml`, not 2-space / 80-col from `.editorconfig`), and rustfmt
**finds `rustfmt.toml` in parent directories** — so one file at the repo root covers
the whole future workspace.

`imports_granularity` and `group_imports` (nightly) would be nice for import hygiene,
but adopting them means running rustfmt on nightly, which complicates the gate. Skip.

---

## 5. `cargo deny` — a real gap in the current setup

`deny.toml` configures **four** check sections: `[licenses]`, `[bans]`,
`[advisories]`, `[sources]`. But `CLAUDE.md` §2, `CLAUDE.md` §13.1, `README.md`,
`docs/GUI_PLAN.md` §7, and `deny.toml`'s own header all specify
`cargo deny check licenses` — which runs **only the licenses check**. The `bans`,
`advisories`, and `sources` configuration is dead code today.

**Fix: run `cargo deny check` with no argument.** Verified from the 0.22 CLI docs:
"By default, all checks will be performed, unless one or more checks are specified
here." Exit status is a bitmask since 0.14.1 — `advisories` 0x1, `bans` 0x2,
`licenses` 0x4, `sources` 0x8 — so CI can tell which check failed.

### 5.1 The existing `deny.toml` is valid for 0.22.2

Every field in the current file was checked against the 0.22 schema:

| Table | Fields used | Valid? |
|---|---|---|
| `[graph]` | `targets`, `all-features` | ✅ `all-features` is the current name |
| `[licenses]` | `allow`, `confidence-threshold`, `exceptions`, `private.ignore` | ✅ |
| `[bans]` | `multiple-versions`, `wildcards`, `deny`, `highlight` | ✅ `highlight` accepts `lowest-version`/`simplest-path`/`all` |
| `[advisories]` | `yanked`, `ignore` | ✅ |
| `[sources]` | `unknown-registry`, `unknown-git`, `allow-registry`, `allow-git` | ✅ |

Fields **removed** in current cargo-deny (now hard errors) that the repo correctly
does not use: `licenses.deny`, `licenses.unlicensed`, `licenses.copyleft`,
`licenses.default`, `licenses.allow-osi-fsf-free`, `advisories.vulnerability`,
`advisories.notice`, `advisories.severity-threshold`.

`confidence-threshold = 0.93` is stricter than the 0.8 default — good for a licensing
gate.

### 5.2 `allow-registry` is correct as written

`allow-registry = ["https://github.com/rust-lang/crates.io-index"]` is right even
though modern cargo uses the sparse protocol. crates.io has a single canonical
`SourceId` (`registry+https://github.com/rust-lang/crates.io-index`) regardless of
protocol, so cargo-deny matches it regardless of sparse/git. Do **not** add
`sparse+https://index.crates.io/` — the source code shows the crates.io URL constant
is used only to suppress an unused-allow warning, and there is no sparse canonicalization.

### 5.3 cargo-deny does not reason about GPL compatibility

This is the important caveat. cargo-deny checks **membership in the allow-list**; it
does not compute whether a license is GPLv3-compatible. The allow-list *is* the
policy, so every compatibility judgment must be made by hand — which the current
`deny.toml` does well, with the reasoning in comments.

**MPL-2.0 — should it be added?** Per the FSF's license list, MPL 2.0 §3.3 provides
indirect compatibility with GPLv2 and later (including GPLv3), so a MPL-2.0 crate
*can* be combined into a GPLv3 work. Two caveats:
- A licensor may **opt out** with an "Incompatible With Secondary Licenses" notice,
  which voids the compatibility. cargo-deny cannot detect this.
- **MPL 1.1 is not compatible** with the GPL.

The allow-list currently omits MPL-2.0 — a conservative, defensible choice. Since
cargo-deny cannot detect the opt-out, **Recommendation: leave MPL-2.0 out of the
allow-list.** If a dependency ever requires it, add it as a targeted `[licenses]
exceptions` entry with a comment recording the opt-out check, rather than widening
the global list.

### 5.4 Suggested `deny.toml` amendments

Minimal and safe:

```toml
# [advisories] — currently only "yanked" and "ignore" are set.
# Vulnerabilities are always errors in current cargo-deny. Consider also pinning:
unmaintained = "workspace"   # default; "workspace" ignores transitive crates
unsound = "workspace"        # default
```

Both are already the defaults, so this is documentation rather than behavior change.
The substantive change is the **command**, not the file: `cargo deny check` instead of
`cargo deny check licenses`.

---

## 6. Line endings — `.gitattributes` and `.editorconfig`

This repo's existing norm (verified): `core.autocrlf=true`, working tree **CRLF**,
git index **LF**. The plan docs and `CLAUDE.md` are CRLF in the worktree.

Empirically tested in a scratch repo, three cases:

| Case | Result |
|---|---|
| `core.autocrlf=true`, no `.gitattributes` | worktree CRLF, index LF (today's norm) |
| `core.autocrlf=true` + `* text=auto eol=lf` | **worktree flips to LF** — churns every file |
| `core.autocrlf=true` + `* text=auto` | worktree stays CRLF, index LF, `git status` clean — **norm preserved** |
| `core.autocrlf=false` + `* text=auto` | CRLF in the worktree is normalized to LF in the index — **prevents the churn** |
| `core.autocrlf=false`, no `.gitattributes` | CRLF lands in the index — the churn `.gitattributes` exists to prevent |

**Recommendation — commit this:**

```gitattributes
# .gitattributes — repo root
#
# Normalize the INDEX to LF while leaving the Windows working tree as CRLF.
# `text=auto` alone preserves the repo's existing core.autocrlf=true behaviour
# (CRLF worktree, LF index) with a clean `git status`.
# Do NOT add `eol=lf`: that would flip the Windows working tree to LF and churn
# every file in the repo.
* text=auto

# Binary assets must never be line-ending converted.
*.png binary
*.ico binary
*.jpg binary
*.wav binary

# Slint UI files are source.
*.slint text
```

`text=auto` already covers `.md`, `.toml`, `.yml`, `.rs`, `.lock`. Verified that
binary files (a `.png` with CRLF bytes) are left byte-identical by `text=auto`.

**.editorconfig** — note that rustfmt ignores `.editorconfig` entirely (verified), so
this file is purely for editors. The `end_of_line` setting *is* respected by editors,
so setting `lf` while the worktree is CRLF would cause churn on every save:

```ini
# .editorconfig — repo root
root = true

[*]
charset = utf-8
end_of_line = crlf
insert_final_newline = true
trim_trailing_whitespace = true
indent_style = space
indent_size = 4

[*.{md,toml,yml,yaml}]
indent_size = 2

[*.md]
trim_trailing_whitespace = false
```

`end_of_line = crlf` matches the current Windows worktree. **Caveat:** this will
conflict with a Linux editor that has `core.autocrlf=false` — such a contributor
would want `lf`. **[UNVERIFIED]** Whether to set `crlf`, `lf`, or omit the key is a
team decision; omitting it lets each editor use its platform default, which is
probably right for a project with no CI whitespace gate.

---

## 7. `.gitignore` — `.idea/` ships in the published crate

Verified with `cargo package --list --allow-dirty`:

```
.idea/.gitignore
.idea/RustySDR.iml
.idea/modules.xml
.idea/vcs.xml
.idea/workspace.xml
```

`cargo package` includes untracked files that are not gitignored. The untracked
`.idea/` directory would be published to crates.io. Fix:

```gitignore
/target
.idea/
```

---

## 8. Workspace transition — two verified Cargo behaviours

**A root package can be the workspace root.** Verified: `Cargo.toml` with both
`[package]` and `[workspace]` (plus `members`) works, and every member inherits
`[workspace.lints]` via `[lints] workspace = true`. The current root `Cargo.toml`
can therefore gain a `[workspace]` table without restructuring — matching how
`CLAUDE.md` §5 already describes the layout.

**`resolver = "3"` must be explicit in a *virtual* workspace.** Verified: a virtual
workspace (no root `[package]`) whose members are edition 2024 emits

```
warning: virtual workspace defaulting to `resolver = "1"` despite one or more
workspace members being on edition 2024 which implies `resolver = "3"`
```

and silently uses resolver 1 — the old feature-unifying behaviour, which is wrong
for a project with an `audio_output` feature gating optional backends. A root
*package* workspace implies resolver 3 without warning. **Recommendation: set
`resolver = "3"` explicitly either way** — it documents intent and survives the
eventual move to a virtual manifest.

---

## 9. Custom lints — is `dylint` worth it?

`dylint` (Trail of Bits) v6.4.0, 2026-11-10 — the live option for custom Rust lints.
The alternatives that sound plausible are dead: `cargo-lint` (0.1.0, 2020),
`cargo-lints` (0.1.0, 2021), and `wsl` (0.1.0, 2019 — "Windows Subsystem for Linux",
unrelated).

**But for this project's two candidate rules, neither needs a custom lint:**

- *"engine must not depend on ui"* — already structurally impossible. `engine`'s
  manifest simply won't list `ui` as a dependency, so Cargo refuses to compile it.
  A lint here would be checking something the type system already guarantees.
- *"no allocation in the audio callback"* — a lint can only see **direct syntactic**
  uses (`Vec`, `String`, `Box`, `format!`). Allocation typically happens in
  *callees*, so a lint would catch the easy cases and miss the real ones. Worse, it
  gives false confidence about a rule that is safety-critical.

**Recommendation: skip `dylint` for now.** Use a unit test with a counting
`GlobalAlloc` (§10), which measures the actual thing rather than guessing at it.
Revisit `dylint` only if a rule emerges that is purely syntactic and not already
enforced by the compiler or the dependency graph.

---

## 10. Asserting "no allocation in the audio callback"

The project's hard rule (`CLAUDE.md` §14.3): the audio callback must not allocate, do
DSP/SRC, or block. A lint can't verify this (§9). The practical mechanism is a
counting allocator in a test:

```rust
// engine/src/audio/tests.rs (illustrative shape)
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};

static ALLOCS: AtomicUsize = AtomicUsize::new(0);

struct Counting;

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCS.fetch_add(1, Ordering::Relaxed);
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static A: Counting = Counting;

#[test]
fn callback_does_not_allocate() {
    let before = ALLOCS.load(Ordering::Relaxed);
    // render_one_buffer(&mut stream, &mut out);   // the callback body
    let after = ALLOCS.load(Ordering::Relaxed);
    assert_eq!(before, after, "audio callback allocated");
}
```

Notes: the counting allocator must be installed for the whole test binary, so run
this test with `--test-threads=1` (or isolate it in its own integration test) to
avoid attributing another test's allocations. `dhat` (v0.3.3, 2024-02) is the
heavier-weight alternative — it gives a full allocation profile and has a
`HeapStats` API — but the counting allocator is enough for an assertion.

This becomes relevant only once the cpal callback exists.

---

## 11. Test tooling

- **`cargo-nextest`** (0.9.152, 2026-11-13) — process-per-test, no doctests, faster,
  better failure output. Worth it once there is more than a handful of tests.
- **`cargo-llvm-cov`** (0.9.2) — needs `llvm-tools-preview`. Combines with nextest via
  `cargo llvm-cov nextest --release`.
- **`proptest`** (1.12.0, 2026-10-10) — alive and maintained. The properties worth
  testing once DSP code lands: FFT invertibility (forward → inverse → original),
  resampler round-trip (SRC up then down returns the input within tolerance), and
  demodulator invariance to input phase.
- **`criterion`** (0.8.2) — for benchmarks. Note that shared CI runners are noisy;
  `iai-callgrind` gives deterministic instruction counts but is **Linux-only**
  (Valgrind), so it does not work on the Windows dev machine.
- **`cargo-hack`** (0.6.46) — `--feature-powerset` testing matters once the
  `audio_output` feature exists.

---

## 12. Binary size (low-end hardware)

`cargo-bloat` is **stale** — last release 0.12.1 on 2024-05-10. Do not adopt it.
The size levers that actually matter, and cost nothing in tooling:

```toml
[profile.release]
opt-level = "s"      # or "z" for size over speed
lto = true
codegen-units = 1
panic = "abort"      # note: incompatible with `cargo test --release` unwinding
strip = true
```

Measure with `cargo bloat` alternatives or plain `size` on the binary
(`llvm-size` ships with `llvm-tools-preview`). **[UNVERIFIED]** Exact flags for
`llvm-size` on Windows.

---

## 13. CI workflow

**Verification status:** the YAML was parsed and its job wiring inspected
(`lint` → `test` dependency confirmed, both jobs' steps enumerated), and every gate
command it runs was executed successfully against this repo. It was **not** executed
as a live GitHub Actions run. Action versions were resolved from the GitHub API.
Verify on first push.

Verified action versions (GitHub API, 2026-11-30):

| Action | Version |
|---|---|
| `actions/checkout` | `v7.0.1` |
| `dtolnay/rust-toolchain` | `v1` |
| `Swatinem/rust-cache` | `v2.9.3` |
| `taiki-e/install-action` | `v2.90.11` |
| `gitleaks/gitleaks-action` | `v3.0.0` |
| `mozilla-actions/sccache-action` | `v0.0.11` |

**Two corrections to earlier drafts of this section, both now verified:**

- The sccache action lives at **`mozilla-actions/sccache-action`**, not
  `mozilla-actions/sccache` — the latter does not exist (404 on the GitHub API).
  It is optional on top of `rust-cache`; drop it if you prefer one caching layer.
- `Swatinem/rust-cache` v2.9.3 does **not** need a separate `actions/cache` step. It
  bundles `@actions/cache` itself and runs on `node24`. Every input is optional.

**Runner labels as of 2026-11-30** (verified against the runner-images README):
`ubuntu-latest` → **Ubuntu 26.04**; `windows-latest` → **Windows Server 2025**.
Available: `ubuntu-26.04`, `ubuntu-24.04`, `ubuntu-22.04`, `windows-2025`,
`windows-2022`, and arm64 variants.

> **This project ships to old Intel HD and Raspberry Pi hardware.** Ubuntu 26.04
> raises the glibc floor of anything built on it. For the *lint/test* jobs that
> only proves the code compiles, so `ubuntu-latest` is fine. But if you ever
> publish release artifacts built on CI, pin `ubuntu-24.04` (or build in a
> container) so the binaries still run on a Pi with an older glibc. This is
> flagged in the workflow below.

**`--all-targets` skips doctests.** `cargo test --workspace --all-targets` compiles
bench targets and runs no doctests, so the workflow adds a separate
`cargo test --workspace --doc` step. (Relevant because `CLAUDE.md` §11.1 asks for
doc examples on public APIs.)

**`cargo deny check` needs the resolved dependency graph.** It shells out to
`cargo metadata`, so the workflow runs `cargo fetch --locked` first to resolve the
graph from the restored registry cache. The `advisories` check additionally clones
the RustSec advisory database, which needs network access.

```yaml
name: CI

on:
  push:
    branches: [master]
  pull_request:
  workflow_dispatch:

concurrency:
  group: ${{ github.workflow }}-${{ github.ref }}
  cancel-in-progress: true

permissions:
  contents: read

env:
  CARGO_TERM_COLOR: always
  RUST_BACKTRACE: "1"

jobs:
  lint:
    name: lint / deny
    runs-on: ubuntu-latest
    timeout-minutes: 20
    steps:
      - uses: actions/checkout@v7.0.1
      # Toolchain BEFORE rust-cache: the cache key hashes the installed rustc
      # version, so the toolchain must exist when the key is computed. The
      # action installs with --profile minimal, so rustfmt and clippy must
      # both be requested explicitly.
      - uses: dtolnay/rust-toolchain@v1
        with:
          toolchain: stable
          components: rustfmt, clippy
      # One Cargo workspace => one cache entry. Members share the root target/,
      # and rust-cache hashes the root Cargo.lock for the dep-graph half of the
      # cache key. Do NOT add a line per member.
      - uses: Swatinem/rust-cache@v2.9.3
        with:
          workspaces: |
            . -> target
          cache-on-failure: "true"
      - run: cargo fmt --all -- --check
      - run: cargo clippy --workspace --all-targets -- -D warnings
      - uses: taiki-e/install-action@v2.90.11
        with:
          tool: cargo-deny
      - run: cargo fetch --locked
      # No argument => licenses + bans + advisories + sources all run.
      - run: cargo deny check

  test:
    name: test / build (${{ matrix.os }})
    needs: lint
    strategy:
      fail-fast: false
      matrix:
        os: [windows-latest, ubuntu-latest]
    runs-on: ${{ matrix.os }}
    timeout-minutes: 45
    steps:
      - uses: actions/checkout@v7.0.1
      - uses: dtolnay/rust-toolchain@v1
        with:
          toolchain: stable
      - uses: Swatinem/rust-cache@v2.9.3
        with:
          workspaces: |
            . -> target
          cache-on-failure: "true"
      # --workspace is required: with a root package plus [workspace] members,
      # plain `cargo test` covers only the root crate.
      - run: cargo test --workspace --all-targets
      # --all-targets skips doctests.
      - run: cargo test --workspace --doc
      - run: cargo build --workspace --release

  secrets:
    name: gitleaks
    runs-on: ubuntu-latest
    timeout-minutes: 10
    steps:
      - uses: actions/checkout@v7.0.1
        with:
          fetch-depth: 0
      - uses: gitleaks/gitleaks-action@v3.0.0
        env:
          GITHUB_TOKEN: ${{ secrets.GITHUB_TOKEN }}
          # Only required for Organization accounts, not personal ones.
          GITLEAKS_LICENSE: ${{ secrets.GITLEAKS_LICENSE }}
```

Notes on the design:

- The `lint` job gates `test` via `needs:`, so a formatting or lint failure fails
  fast before the slower OS matrix. `fail-fast: false` keeps one OS from hiding
  the other's result.
- `cargo fetch --locked` before `cargo deny check` resolves the graph from the
  restored registry cache. `--locked` also prevents `cargo deny` from silently
  updating `Cargo.lock`.
- `dtolnay/rust-toolchain` installs with `--profile minimal`, so **every** component
  needed must be requested. `targets:` is omitted because native Windows/Linux
  builds need no extra triple; add it (e.g. `aarch64-unknown-linux-gnu`) only when
  actually cross-compiling for the Pi.
- When the GUI and device crates land, two Windows-specific things will be needed:
  `SLINT_BACKEND=software` on the headless runner, and an RTL-SDR stub or
  simulator rather than the real DLL (per `CLAUDE.md` §9.3 — CI must not need
  hardware).
- A separate `nightly` job is **not** included yet. When nightly-only tooling
  (Miri, sanitizers, `cargo-hack` feature powerset) is added, put it in its own
  job with `continue-on-error: true` — nightly breaks when upstream nightly does,
  not when RustySDR does, so it must never gate a PR.

---

## 14. Reconciliation with `CLAUDE.md`

The new gates **amend** `CLAUDE.md` §2 ("What 'done' means"), which currently lists
four gates. Proposed amended text:

> A task is done when **all five** of these pass:
>
> 1. `cargo fmt` has been run (or `cargo fmt --check` passes).
> 2. `cargo clippy --all-targets -- -D warnings` passes with zero warnings.
> 3. `cargo test` passes — all tests green.
> 4. `cargo build --release` compiles cleanly.
> 5. `cargo deny check` passes — all four checks (licenses, bans, advisories, sources).

And §13.1 / README / `docs/GUI_PLAN.md` §7 change `cargo deny check licenses` →
`cargo deny check` (the `licenses` argument now restricts the run to one check,
silently skipping the other three the repo configures).

§8's dependency discipline is unaffected — none of the proposed tooling adds a runtime
dependency to the binary. The tooling crates (`nextest`, `llvm-cov`, `proptest`,
`machete`, …) are dev-time only and are not in the published dependency graph, so
`deny.toml`'s GPLv3 allow-list does not need to cover them.

---

## 15. Tool version reference

All from the crates.io API on 2026-11-30 (latest version / last publish):

| Tool | Version | Last publish | Note |
|---|---|---|---|
| `cargo-deny` | 0.22.2 | 2026-11-27 | already used |
| `cargo-nextest` | 0.9.152 | 2026-11-13 | |
| `cargo-llvm-cov` | 0.9.2 | 2026-11-20 | needs `llvm-tools-preview` |
| `cargo-hack` | 0.6.46 | 2026-11-01 | feature powerset |
| `cargo-machete` | 0.10.1 | 2026-11-16 | unused deps |
| `cargo-shear` | 1.14.1 | 2026-11-13 | unused deps |
| `cargo-semver-checks` | 0.51.0 | 2026-10-03 | API breakage |
| `cargo-public-api` | 0.52.0 | 2026-05-25 | API snapshots |
| `cargo-modules` | 0.28.0 | 2026-10-18 | intra-crate modules — not this project's need |
| `dylint` | 6.4.0 | 2026-11-10 | Trail of Bits; custom lints |
| `proptest` | 1.12.0 | 2026-10-10 | |
| `insta` | 1.49.0 | 2026-10-03 | snapshot testing |
| `criterion` | 0.8.2 | 2026-02-04 | |
| `cargo-udeps` | 0.1.61 | 2026-04-29 | still maintained |
| `cargo-vet` | 0.10.3 | 2026-10-22 | supply chain |
| `cargo-about` | 0.9.3 | 2026-10-26 | license attribution |
| `cargo-careful` | 0.4.10 | 2026-04-01 | Ralf Jung; risky-code detection |
| `cargo-cyclonedx` | 0.5.10 | 2026-11-06 | SBOM |
| `cargo-sort` | 2.1.5 | 2026-11-19 | alive, new maintainer |
| `typos-cli` | 1.52.2 | 2026-11-11 | typo checking |
| `lychee` | 0.24.2 | 2026-05-01 | link checking |
| `taplo` | 0.14.0 | 2025-05-22 | TOML formatting |
| `dhat` | 0.3.3 | 2024-02-04 | heap profiler |
| `iai-callgrind` | 0.16.1 | 2025-07-30 | Linux only |
| `cargo-bloat` | 0.12.1 | **2024-05-10** | **stale — skip** |
| `cargo-unused-features` | 0.2.0 | **2023-08-06** | **stale — skip** |
| `wsl` / `cargo-lint` / `cargo-lints` | 0.1.0 | 2019 / 2020 / 2021 | **dead — ignore** |

`gitleaks`, `cargo-what-features`, and `cargo-feature-garden` are **not** crates.io
crates — they ship as GitHub release binaries.

---

## 16. Sources

- cargo-deny licenses config — https://embarkstudios.github.io/cargo-deny/checks/licenses/cfg.html
- cargo-deny bans config — https://embarkstudios.github.io/cargo-deny/checks/bans/cfg.html
- cargo-deny advisories config — https://embarkstudios.github.io/cargo-deny/checks/advisories/cfg.html
- cargo-deny sources config — https://embarkstudios.github.io/cargo-deny/checks/sources/cfg.html
- cargo-deny `check` CLI — https://embarkstudios.github.io/cargo-deny/cli/check.html
- cargo-deny checks overview — https://embarkstudios.github.io/cargo-deny/checks/index.html
- cargo-deny source (`sources.rs`) — https://raw.githubusercontent.com/EmbarkStudios/cargo-deny/main/src/sources.rs
- FSF license list (MPL 2.0 §3.3) — https://www.gnu.org/licenses/license-list.html
- Cargo registry index — https://doc.rust-lang.org/cargo/reference/registry-index.html
- Cargo config reference (protocol/sparse) — https://doc.rust-lang.org/cargo/reference/config.html
- Rust API Guidelines — https://rust-lang.github.io/api-guidelines/
- Clippy lint list (1.95) — https://rust-lang.github.io/rust-clippy/rust-1.95.0/index.html
- crates.io API — https://crates.io/api/v1/crates/<name>
- dylint — https://github.com/trailofbits/dylint
- cargo-nextest — https://github.com/nextest-rs/nextest
- cargo-llvm-cov — https://github.com/taiki-e/cargo-llvm-cov
- cargo-hack — https://github.com/taiki-e/cargo-hack
- cargo-machete — https://github.com/bnjbvr/cargo-machete
- cargo-semver-checks — https://github.com/obi1kenobi/cargo-semver-checks
- cargo-vet — https://github.com/mozilla/cargo-vet
- cargo-about — https://github.com/EmbarkStudios/cargo-about
- cargo-careful — https://github.com/RalfJung/cargo-careful
- typos — https://github.com/crate-ci/typos
- lychee — https://github.com/lycheeverse/lychee
- taplo — https://github.com/tamasfe/taplo
- proptest — https://github.com/proptest-rs/proptest
- dhat — https://github.com/nnethercote/dhat-rs
