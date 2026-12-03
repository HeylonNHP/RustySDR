# RustySDR Tooling & Quality-Gate Plan

**Status:** the §2.1 "commit now" bucket has been **implemented**. The files listed in
§2.1 now exist in the repo, and the gate commands in `CLAUDE.md` §2 have been updated to
match. The §2.2 and §2.3 buckets are still proposals.

**Scope:** linters, formatters, and structural controls that a high-quality Rust project
should have, evaluated against *this* repo's constraints (GPL-3.0-only, real-time audio
callback, CPU DSP hot path, Windows + Linux, low-end hardware).

**Provenance:** most technical claims below were verified directly against the
local Rust 1.95.0 toolchain (compile-and-observe), the primary cargo-deny 0.22.2
docs, the crates.io API, and the GitHub API. Two research subagents contributed
the CI workflow (§13) and the custom-lint/allocation-testing sections (§9, §10,
§11.5); their load-bearing claims — the sccache action name, the runner labels,
`dylint`'s MSRV, Miri's Windows support, and the sanitizer target list — were
re-verified independently before being accepted. Items marked **[UNVERIFIED]**
were not independently confirmed and should be checked before adoption.

### Two places where implementation diverged from this plan

Both are recorded here because the reasoning matters more than the change:

1. **`rust-toolchain.toml` pins an exact version and does not request `llvm-tools-preview`**,
   where §3 originally recommended `channel = "stable"` with all three components.
   Adding the file with `stable` and `llvm-tools-preview` caused rustup to attempt a
   toolchain reinstall, which failed on this machine and left the `stable` toolchain
   half-updated (the `cargo` and `clippy` components were deleted and could not be
   restored; recovery took removing stale component files and reinstalling). Two
   lessons, both now reflected in the file and in `CLAUDE.md` §2:

   - **Pin the exact version.** `channel = "stable"` makes every machine potentially
     pick up a new compiler — and makes rustup sync the channel on first use. Pinning
     the exact version (currently `1.100.1`) keeps CI and local builds identical, and
     rustup reuses an existing install instead of reinstalling.
   - **Never request a component a contributor might not have.** `llvm-tools-preview`
     is only needed by `cargo-llvm-cov`, which is not in the current gate set. It is
     requested directly in the CI workflow when actually needed.

2. **The lint table is package-level (`[lints.rust]` / `[lints.clippy]`), not
   `[workspace.lints]`.** §4.1 flagged that `[workspace.lints]` needs a `[workspace]`
   table, which the repo does not have yet — adding one would make the repo a
   workspace root before `messages/`/`engine/`/`ui/` exist. The package-level form is
   verified to behave identically (same `priority` support, same lint-name
   validation) and moves to `[workspace.lints]` when the crates land. `CLAUDE.md` §2
   records this migration.

---

## 1. Where the repo stands today

| Gate | Status |
|---|---|
| `cargo fmt --check` | ✅ passes |
| `cargo clippy --all-targets -- -D warnings` | ✅ passes |
| `cargo test` | ✅ passes (25 tests across the workspace) |
| `cargo build --release` | ✅ passes |
| `cargo deny check licenses` | ⚠️ **not installed on this machine**; runs only 1 of 4 configured checks (§5) |

Toolchain present: rustc/cargo 1.100.1 stable (edition 2024 native). Components installed:
`clippy`, `rustfmt`, `rust-src`, `rust-docs`. **Not** installed: `llvm-tools-preview`,
`miri`. rustup toolchains: `stable-msvc` (default), `stable-gnu`, `1.85.0-msvc`,
`1.88.0-msvc`, `1.95.0-msvc`, `1.100.1-msvc`. Node 22.22.3, Python 3.14.4, uv 0.11.21
available; no pipx.

Absent: `CHANGELOG.md`, `CONTRIBUTING.md`, `SECURITY.md`.

`.gitignore` contains `/target`, `.idea/` and `*.cu8`. The workspace has four crates
(`messages`, `engine`, `ui`, `settings`) plus the binary; `Cargo.lock` is committed
(correct — this is a binary).

Radio support links against `librtlsdr`, so `cargo` commands need `--no-default-features`
where that library is not installed — on Windows, for example.

---

## 2. Ranked recommendations

### 2.1 Commit now

All 13 items below are **implemented**. See the "Two places where implementation
diverged from this plan" note at the top.

| # | Item | Why |
|---|---|---|
| 1 | `rust-toolchain.toml` pinning the channel + components | Reproducible toolchain for every contributor and CI job |
| 2 | `rust-version = "1.95.0"` in `Cargo.toml` | Needed by `slint` 1.19.1; was 1.85.0, the edition-2024 floor |
| 3 | `[workspace.lints]` with a modest, verified lint set | Makes the lint policy declarative and consistent across crates |
| 4 | Stable-only `rustfmt.toml` | Pins formatting so `cargo fmt --check` is meaningful |
| 5 | `.gitattributes` with `* text=auto` | Locks in the existing CRLF-worktree/LF-index norm; stops CRLF blobs entering the index (§6) |
| 6 | `.idea/` in `.gitignore` | `.idea/` currently ships inside `cargo package` (§7) |
| 7 | One GitHub Actions workflow: Windows + Linux | The project targets both; nothing is enforced automatically today |
| 8 | `cargo deny check` (drop the `licenses` argument) | Activates three checks the repo already configures but never runs (§5) |
| 9 | `.editorconfig` | Editors format consistently; must not fight the git norm (§6) |
| 10 | `.github/dependabot.yml` for `cargo` + `github-actions` | Keeps deps and action versions current without a human |
| 11 | A CI check that `engine` never gains a dependency edge on `ui` | Cargo permits a **dev-dependency** cycle, which is the one real hole in the crate-boundary rule (§9.1) |
| 12 | `typos.toml` + a typos gate | Catches spelling errors in prose; 4 findings on this repo today, all one crate name (§14.1) |
| 13 | `lychee.toml` + a lychee gate | The **only** tool that validates the cross-file `#anchor` links into `ARCH_PLAN.md` (§14.2) |

### 2.2 Add when the code exists

| # | Item | Trigger |
|---|---|---|
| 14 | `cargo-nextest` | Once there are >1 test; also lets a counting-allocator test run `--test-threads=1` |
| 15 | `cargo-llvm-cov` | Once there is meaningful DSP code to cover |
| 16 | `proptest` | When FFT / resampler / demod code lands (§11) |
| 17 | `assert_no_alloc` (or `allocation_counter`) test asserting zero allocation in the audio callback | When the cpal callback exists (§10) |
| 18 | `cargo-hack --feature-powerset` | When the `audio_output` Cargo feature is added |
| 19 | `cargo-machete` / `cargo-shear` | Once the dependency set is non-trivial |
| 20 | `cargo-semver-checks` | Before the first published release of `messages/` |
| 21 | TSan and ASan in a **Linux-only** CI job | Once there is real threading — TSan is the only tool that can find a DSP↔audio data race (§11.5) |
| 22 | Miri over the pure-math code, in a nightly CI job | Once there is `unsafe` in the device/FFI layer to check (§11.5) |
| 23 | `dylint` for a custom lint | Only if a rule can't be expressed otherwise — and note it isn't installable on 1.95 (§9.2) |

### 2.3 Skip or defer

| Item | Why |
|---|---|
| `eol=lf` in `.gitattributes` | Would flip the Windows worktree from CRLF to LF — churn the whole repo (§6) |
| markdown auto-formatters (prettier, mdformat, markdownlint) | The hand-aligned ASCII tables and workspace tree in `CLAUDE.md` + `docs/` would be mangled. Use non-destructive checkers instead |
| Sanitizers (ASan/TSan) on Windows | No `*-windows-*` target is supported by `-Zsanitizer` at all — these are Linux/macOS-only, so they belong in a Linux CI job (§11) |
| Miri over FFI code | Miri "has no access to most platform-specific APIs or FFI", so it cannot run `cpal`/ALSA/WASAPI at all — scope it to pure DSP math with `#[cfg_attr(miri, ignore)]` on device/audio tests |
| `iai-callgrind` | Requires Valgrind → Linux only; no Windows |
| `cargo-bloat` | Last release 0.12.1, 2024-05-10 — ~2.5 years stale |
| `wsl`, `cargo-lint`, `cargo-lints` | Dead (2019 / 2020 / 2021). `wsl` is "Windows Subsystem for Linux", unrelated to linting |
| `cargo-sort` | Alive (2.1.5, 2026-11-19) but `taplo` or manual ordering is enough for one manifest |
| `cargo-unused-features` | Last release 2023-08-06 — 3 years stale |
| `dylint` | Not installable here: 6.4.0's MSRV is **1.98** and this machine is on 1.100.1. Lint crates also need nightly + `rustc-dev` and are pinned to one nightly's internals (§9) |

> **Correction to an earlier draft of this table:** Miri *does* support Windows.
> Its README states "All Rust Tier 1 targets are supported by Miri" and "Windows is
> supported less well" — from Windows it recommends
> `--target x86_64-unknown-linux-gnu` for better platform coverage. Miri is also
> very much alive (20 commits on 2026-11-29 alone). The real limits are
> nightly-only and no-FFI, not the operating system. Miri is therefore *not* on
> the skip list; it is a "later, Linux CI job" item (§2.2 #18).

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
what a local build should surprise you with. It also means rustup syncs the channel
on first use, which is a slow and fragile operation (see the note at the top of this
document for what that cost here). **Recommendation: pin an exact version** —
currently `channel = "1.100.1"` — and let CI enforce the policy. Bump the pin
deliberately, in a commit, so the change is visible in the history.

**MSRV:** `rust-version = "1.95.0"`, raised from 1.85.0 on 2026-11-30 because the planned `slint`
1.19.1 needs 1.95 (see [MVP_PLAN.md](./MVP_PLAN.md)). CI's `msrv` job passes on it.

> **The MSRV and the pinned toolchain are deliberately different.** `rust-version`
> is the oldest compiler the code must build on; `rust-toolchain.toml` is the one we
> actually develop against. Keeping them apart means you can use a modern compiler
> without accidentally depending on a feature newer than the MSRV — and CI's `msrv`
> job is what catches that, since nothing else would.

> **What `rust-version` does and does not do.** It guides Cargo's *dependency
> resolution* (Cargo will prefer dependency versions that still support 1.95.0) and
> is what `cargo-msrv` reports against. It does **not** stop a contributor from
> building with a newer compiler on their own — for that, CI's `msrv` job installs
> the 1.95.0 toolchain explicitly.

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
# Duplicate versions come with the GUI toolkit's dependency tree; `cargo deny` still lists them.
multiple_crate_versions = "allow"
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
msrv = "1.95.0"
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
# Spec: https://editorconfig.org/
#
# NOTE: rustfmt does NOT read .editorconfig — this file is for editors only.
# NOTE: end_of_line is deliberately NOT set globally. `.gitattributes`'s
#   `* text=auto` already guarantees the index stays LF no matter what an
#   editor writes (verified), so end_of_line only affects worktree aesthetics.
#   Setting `lf` would churn every file on save in a Windows editor; setting
#   `crlf` would force CRLF worktrees on Linux contributors. Omitting the key
#   leaves each editor on its platform default, and git normalizes the index
#   regardless.

root = true

[*]
charset = utf-8
insert_final_newline = true
trim_trailing_whitespace = true
indent_style = space
indent_size = 4

[*.{md,toml,yml,yaml}]
indent_size = 2

[*.md]
# Markdown uses two trailing spaces for a hard line break; trimming breaks it.
trim_trailing_whitespace = false

[*.{bat,cmd}]
end_of_line = crlf

[*.sh]
indent_size = 2
```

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

- *"engine must not depend on ui"* — already structurally impossible for normal
  dependencies. `engine`'s manifest simply won't list `ui`, so Cargo refuses to
  compile it. A lint here would be checking something the type system already
  guarantees. **There is one real gap, though — see below.**
- *"no allocation in the audio callback"* — a lint can only see **direct syntactic**
  uses (`Vec`, `String`, `Box`, `format!`). Allocation typically happens in
  *callees* — `rubato`'s internal buffers, `fft.process(...)`, a `pop_into` that
  reallocates — and a dylint lint operates on the HIR of a **single crate**, so it
  cannot see into `rubato`/`ringbuf`/`realfft` at all. Worse, it gives false
  confidence about a rule that is safety-critical.

### 9.1 The one real gap: a dev-dependency cycle

Cargo forbids cycles between **normal** dependencies, so `engine → ui` cannot
happen. But Cargo **permits a dev-dependency cycle**: `engine` may dev-depend on
`ui` while `ui` normally depends on `engine`. Verified by building exactly that
shape — it compiles, and `engine`'s integration test can call `ui`:

```toml
# engine/Cargo.toml — legal, and a hole in the crate-boundary rule
[dev-dependencies]
ui = { path = "../ui" }
```

That would let `engine/tests/` reach into `ui` types, which is exactly the
coupling the architecture forbids. A HIR lint cannot catch it either — it cannot
see the dependency graph. **The correct enforcement is a CI check on the
dependency graph.** `cargo metadata` gives the precise answer, including the
dependency kind:

```bash
# fail if `engine` ever gains an `ui` edge, normal or dev
cargo metadata --format-version 1 --no-deps | python -c "
import sys, json
meta = json.load(sys.stdin)
pkgs = {p['name']: p for p in meta['packages']}
engine = pkgs.get('engine')
if engine is None:
    sys.exit(0)
bad = [(d['name'], d['kind']) for d in engine['dependencies'] if d['name'] == 'ui']
if bad:
    print('engine must not depend on ui: ' + repr(bad))
    sys.exit(1)
"
```

Verified against a scratch workspace: this reports the violation for a
dev-dependency edge and stays silent when there is none. `cargo tree` also works
(`-e normal,dev` includes dev edges), but matching on its output requires a
regex that could false-positive on a similarly-named package — `cargo metadata`
compares package names exactly.

This is the single highest-value tooling addition available today: it costs one
shell step and it protects the project's hardest invariant.

### 9.2 Why skip `dylint` anyway

Beyond the fact that neither rule needs it (§9.1), `dylint` is a poor fit here:

- **Not installable on this machine.** `dylint` 6.4.0's `rust-version` is
  **1.98** (verified via the crates.io API); this machine is on 1.100.1. Lint
  crates additionally need a **nightly** toolchain with `rustc-dev`, because they
  link against `rustc_driver` and use `rustc_private` APIs.
- **A permanent maintenance tax.** `clippy_utils` "provides no stability
  guarantees for its APIs", and a lint crate is pinned to one nightly's
  `rustc_lint` internals — it must be rebuilt whenever nightly moves.
- **Wrong instrument.** The rule is a *runtime* property; a lint is syntactic.

For reference, the real API is not `dylint::lint!` (which does not exist) but
`dylint_linting::impl_late_lint!` / `declare_late_lint!` from the separate
`dylint_linting` crate, implementing `LateLintPass` with `check_expr`/`check_fn`
hooks. The lint crate needs `crate-type = ["cdylib", "rlib"]`, and
`cargo dylint` (checking is the default; the only subcommands are `list`, `new`,
`upgrade`) builds and dlopens it.

**Recommendation: skip `dylint`.** Use a unit test with an allocation-counting
or allocation-forbidding allocator (§10), which measures the actual thing rather
than guessing at it. Revisit only if a rule emerges that is purely syntactic and
not already enforced by the compiler or the dependency graph.

---

## 10. Asserting "no allocation in the audio callback"

The project's hard rule (`CLAUDE.md` §14.3): the audio callback must not allocate, do
DSP/SRC, or block. A lint can't verify this (§9). Three mechanisms, in order of
fit.

### 10.1 `assert_no_alloc` — best fit for a hard rule

[`assert_no_alloc`](https://docs.rs/assert_no_alloc/1.1.2/assert_no_alloc/)
(v1.1.2, last published 2021-08-03) installs an allocator that **temporarily
forbids allocations on the current thread**, and aborts or warns if something
allocates anyway. Crucially, it scopes naturally to a function call, which is
exactly the shape of the rule:

```rust
use assert_no_alloc::*;

// debug-only by default; `disable_release` controls the release behaviour
#[global_allocator]
static A: AllocDisabler = AllocDisabler;

#[test]
fn callback_does_not_allocate() {
    let out = assert_no_alloc(|| audio::fill_audio_out(&mut buf));
    // any allocation inside the callback would have aborted the test
}
```

Caveats: it forbids allocation **on the current thread**, so the test must call
the callback directly on the test thread — which is what you want anyway, since
you can't run a real cpal stream in CI. It is a dev-dependency only, so it never
enters the published crate's dependency graph. Last publish was 2021, but the
crate is tiny and stable.

### 10.2 `allocation_counter` — best if you want a number

[`allocation_counter`](https://docs.rs/allocation_counter/latest/allocation_counter/)
(v0.8.1, 2023-09-21) counts allocations and returns an `AllocationInfo` with
`count_total`, `bytes_total`, `count_max`, etc. It installs the counting
allocator for you (behind the `count-allocations` feature), so there is no
hand-written `GlobalAlloc`:

```rust
let info = allocation_counter::measure(|| {
    dsp::process_buffer(&mut buf);
});
assert_eq!(info.count_total, 0);
```

`opt_out(|| { ... })` excludes a nested region. Caveats: counting is
**thread-local** — allocations on another thread are not counted, which is a
footgun if the code under test spawns a thread. `#[global_allocator]` conflicts
with `dhat` and `assert_no_alloc`, so pick one per test binary.

### 10.3 A hand-rolled counting `GlobalAlloc` — no new dependency

If you'd rather add no dependency at all, this is the shape (illustrative — the
`realloc` arm matters, since a `Vec` growing in the callback is an allocation
that `alloc` alone would miss):

```rust
// engine/tests/no_alloc.rs — its own integration-test file, so the
// #[global_allocator] does not affect other tests
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

static COUNTING: AtomicBool = AtomicBool::new(false);
static ALLOC_COUNT: AtomicU64 = AtomicU64::new(0);

struct Counting;

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if COUNTING.load(Ordering::Relaxed) {
            ALLOC_COUNT.fetch_add(1, Ordering::Relaxed);
        }
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        if COUNTING.load(Ordering::Relaxed) {
            ALLOC_COUNT.fetch_add(1, Ordering::Relaxed);
        }
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static GLOBAL: Counting = Counting;
```

The counting path itself must not allocate — `fetch_add` doesn't.

### 10.4 `dhat` — for profiling, not for asserting

[`dhat`](https://docs.rs/dhat/latest/dhat/) (v0.3.3, 2024-02) gives a full
allocation profile with a `HeapStats` API (`total_blocks`, `total_bytes`,
`max_blocks`, …), so you can assert
`dhat::assert_eq!(stats.total_blocks, 0)`. It is heavier than the above for a
"zero allocations" assertion — its real value is finding *where* allocations
happen when you suspect a leak. Caveats: only one profiler may run at a time, so
it needs one heap test per integration-test file (or `--test-threads=1`), and
`HeapStats::get()` panics if no profiler is running.

### 10.5 The seam matters more than the tool

Whatever mechanism you choose, the callback has to be **callable directly**. Give
the cpal callback a named function it merely forwards to — e.g.
`fn fill_audio_out(&self, out: &mut [f32])` — and keep the DSP stages as pure
functions over pre-allocated `&mut [f32]` slices. A testable seam beats any
lint, and it is what makes this rule checkable at all.

This becomes relevant only once the cpal callback exists.

---

## 11. Test tooling

- **`cargo-nextest`** (0.9.152, 2026-11-13) — process-per-test, no doctests, faster,
  better failure output. Worth it once there is more than a handful of tests.
  A bonus for this project: process-per-test means the global allocator used by
  the allocation tests (§10) is naturally isolated per test, so
  `--test-threads=1` is not needed. Windows is supported, though process creation
  is slow there.
- **`cargo-llvm-cov`** (0.9.2) — needs `llvm-tools-preview`. Combines with nextest via
  `cargo llvm-cov nextest --release`. Treat it as a **review aid** (an untested-code
  map), not a quality gate: line coverage is a weak proxy for DSP correctness —
  "the demodulator branch was executed" says nothing about whether it is *right*.
- **`proptest`** (1.12.0, 2026-10-10) — alive and maintained. Dev-dependency only;
  never in `engine`'s normal deps, or it drags `rand` into the shipped binary.
  The properties worth testing once DSP code lands, in descending value:
  1. **Fast FFT matches a naive O(n²) DFT reference.** This is the strongest
     oracle — it catches window-application order, scaling, bin-ordering, and
     DC/Nyquist placement bugs that a round-trip test would miss entirely.
     Keep `cases` modest (32) since the naive DFT dominates runtime.
  2. **FFT forward → inverse round-trip** (divide by N, since rustfft's inverse
     is unscaled).
  3. **Resampler round-trip** — SRC up then down returns the input within tolerance.
  4. **Demodulator invariance** to input phase and absolute amplitude.
- **`criterion`** (0.8.2) — for benchmarks. Note that shared CI runners are noisy;
  `iai-callgrind` gives deterministic instruction counts but is **Linux-only**
  (Valgrind), so it does not work on the Windows dev machine.
- **`cargo-hack`** (0.6.46) — `--feature-powerset` testing matters once the
  `audio_output` feature exists.

### 11.5 Sanitizers — the answer for the DSP/audio thread race

This project has a DSP thread, an audio callback thread, and atomics/ring buffers
between them. **ThreadSanitizer is the only tool that answers "is there a data
race between the DSP thread and the audio thread?"** — which is the highest-value
late addition for this architecture.

```sh
export RUSTFLAGS=-Zsanitizer=thread RUSTDOCFLAGS=-Zsanitizer=thread
cargo run -Zbuild-std --target x86_64-unknown-linux-gnu
```

**Linux/macOS only** — `-Zsanitizer` supports no `*-windows-*` target at all, so
this belongs in a Linux CI job (or a container/WSL2 runner), never on the Windows
matrix. `-Zbuild-std` is strongly recommended: without an instrumented standard
library, detection is unreliable. TSan also does not understand
`std::sync::atomic::fence` or inline-asm synchronization, and uninstrumented
code causes false positives.

**AddressSanitizer** catches the buffer overruns that matter most here — in the
FFT/window/SRC path, where rustfft and rubato write into pre-allocated buffers
and a silent off-by-one corrupts audio rather than crashing:

```sh
export RUSTFLAGS=-Zsanitizer=address RUSTDOCFLAGS=-Zsanitizer=address
cargo run -Zbuild-std --target x86_64-unknown-linux-gnu
```

Both require nightly. Rust's 2026 goal includes stabilizing MemorySanitizer and
ThreadSanitizer support, with ASan/LSan "close to being stabilized" — re-check
in a year, since ASan may reach stable.

**Miri** is a different tool: it interprets the program and finds UB (out-of-bounds,
use-after-free, uninitialized reads, invalid `unreachable_unchecked`, aliasing
violations). It requires nightly, and because "Miri runs the program as a
platform-independent interpreter", it **cannot run `cpal`/ALSA/WASAPI at all** —
scope it to pure DSP math and mark device/audio tests
`#[cfg_attr(miri, ignore)]`. It does support Windows (see the correction in
§2.3), but a Linux CI job is the better home for it.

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

# Superseded runs on the same branch are pointless: cancel them.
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
    name: lint / deny / docs
    runs-on: ubuntu-latest
    timeout-minutes: 20
    steps:
      - uses: actions/checkout@v7.0.1

      # Toolchain BEFORE rust-cache: the cache key hashes the installed rustc
      # version, so the toolchain must be present when the key is computed. The
      # action installs with --profile minimal, so rustfmt and clippy must both
      # be requested explicitly.
      - uses: dtolnay/rust-toolchain@v1
        with:
          # Must match rust-toolchain.toml (1.100.1), or CI would run a
          # different compiler than local builds -- and rustfmt output differs
          # between versions, so `cargo fmt --check` could fail only in CI.
          toolchain: 1.100.1
          components: rustfmt, clippy

      # One Cargo workspace => one cache entry. Members share the root target/,
      # and rust-cache hashes the root Cargo.lock for the dep-graph half of the
      # cache key. Do NOT add a line per member.
      - uses: Swatinem/rust-cache@v2.9.3
        with:
          workspaces: |
            . -> target
          cache-on-failure: "true"

      # engine's `rtlsdr` feature, on by default, links against librtlsdr, and its
      # `audio_output` feature, also on by default, needs the ALSA headers.
      - name: Install librtlsdr and the ALSA headers
        run: sudo apt-get update && sudo apt-get install -y librtlsdr-dev libasound2-dev libfontconfig1-dev

      - run: cargo fmt --all -- --check
      - run: cargo clippy --workspace --all-targets -- -D warnings

      # The crate boundary is enforced by the dependency graph, but Cargo permits
      # a dev-dependency cycle -- so `engine` could legally dev-depend on `ui`.
      # Check the graph explicitly. See docs/TOOLING_PLAN.md section 9.1.
      - name: Check crate boundaries
        shell: bash
        run: |
          cargo metadata --format-version 1 --no-deps | python3 -c "
          import sys, json
          meta = json.load(sys.stdin)
          pkgs = {p['name']: p for p in meta['packages']}
          internal = {'messages', 'engine', 'ui', 'settings', 'RustySDR'}
          forbidden = {
              'messages': internal,
              'engine': {'ui', 'settings', 'RustySDR'},
              'ui': {'engine', 'settings', 'RustySDR'},
              'settings': {'engine', 'ui', 'RustySDR'},
          }
          bad = [(name, d['name'], d['kind'])
                 for name, banned in forbidden.items()
                 for d in pkgs[name]['dependencies']
                 if d['name'] in banned]
          if bad:
              print('::error::crate boundary broken: ' + repr(bad))
              sys.exit(1)
          "

      # Install the tools first. Note the names: taiki-e/install-action knows
      # `typos` (alias `typos-cli`) but does NOT know `lychee` -- lychee ships as
      # a GitHub release binary, installed below.
      - uses: taiki-e/install-action@v2.90.11
        with:
          tool: cargo-deny,typos

      - name: Install lychee
        shell: bash
        run: |
          LYCHEE_VERSION=0.24.2
          mkdir -p "$HOME/.local/bin"
          curl -sSL "https://github.com/lycheeverse/lychee/releases/download/lychee-v${LYCHEE_VERSION}/lychee-x86_64-unknown-linux-gnu.tar.gz" \
            | tar -xz -C "$HOME/.local/bin" --strip-components=1 lychee-x86_64-unknown-linux-gnu/lychee
          echo "$HOME/.local/bin" >> "$GITHUB_PATH"
          lychee --version

      - run: cargo fetch --locked

      # No argument => licenses + bans + advisories + sources all run.
      - run: cargo deny check

      - name: Spell check the docs
        run: typos CLAUDE.md README.md docs/ src/ tests/ messages/ engine/ ui/ settings/ Cargo.toml deny.toml

      # --offline keeps this to local files; --include-fragments validates the
      # cross-file #anchor links into ARCH_PLAN.md.
      - name: Check documentation links
        run: lychee --offline --no-progress --include-fragments "CLAUDE.md" "README.md" "docs/*.md"

  test:
    name: test / build (${{ matrix.os }})
    needs: lint
    strategy:
      fail-fast: false
      matrix:
        include:
          - os: ubuntu-latest
            features: ""
          # librtlsdr is not set up on Windows yet, so build without radio support.
          - os: windows-latest
            features: "--no-default-features"
    runs-on: ${{ matrix.os }}
    timeout-minutes: 45
    steps:
      - uses: actions/checkout@v7.0.1

      - uses: dtolnay/rust-toolchain@v1
        with:
          # Must match rust-toolchain.toml (1.100.1), or CI would run a
          # different compiler than local builds -- and rustfmt output differs
          # between versions, so `cargo fmt --check` could fail only in CI.
          toolchain: 1.100.1

      - uses: Swatinem/rust-cache@v2.9.3
        with:
          workspaces: |
            . -> target
          cache-on-failure: "true"

      # engine's `rtlsdr` feature, on by default, links against librtlsdr, and its
      # `audio_output` feature, also on by default, needs the ALSA headers.
      - name: Install librtlsdr and the ALSA headers
        if: runner.os == 'Linux'
        run: sudo apt-get update && sudo apt-get install -y librtlsdr-dev libasound2-dev libfontconfig1-dev

      # --workspace covers every crate, not only the default members.
      - run: cargo test --workspace --all-targets ${{ matrix.features }}

      # --all-targets skips doctests.
      - run: cargo test --workspace --doc ${{ matrix.features }}

      - run: cargo build --workspace --release ${{ matrix.features }}

  msrv:
    name: MSRV build
    runs-on: ubuntu-latest
    timeout-minutes: 20
    steps:
      - uses: actions/checkout@v7.0.1

      # `rust-version` in Cargo.toml is the MSRV: the oldest compiler the code
      # must build on. The pinned toolchain (1.100.1) is deliberately newer, so
      # without this job nothing would catch a change that breaks the MSRV --
      # e.g. using an API stabilized after it. Keep this version in step with
      # the `rust-version` field in Cargo.toml.
      - uses: dtolnay/rust-toolchain@v1
        with:
          toolchain: 1.95.0
          components: rustfmt, clippy

      - uses: Swatinem/rust-cache@v2.9.3
        with:
          workspaces: |
            . -> target
          cache-on-failure: "true"

      # engine's `rtlsdr` feature, on by default, links against librtlsdr, and its
      # `audio_output` feature, also on by default, needs the ALSA headers.
      - name: Install librtlsdr and the ALSA headers
        run: sudo apt-get update && sudo apt-get install -y librtlsdr-dev libasound2-dev libfontconfig1-dev

      - run: cargo build --workspace --all-targets

      # The lint gate runs on the pinned toolchain (1.100.1), which may accept
      # code the MSRV rejects -- a newer compiler can suggest an API that does
      # not exist in 1.95.0. Running the lint gate here too catches that.
      - run: cargo fmt --all -- --check
      - run: cargo clippy --workspace --all-targets -- -D warnings

  secrets:
    name: gitleaks
    runs-on: ubuntu-latest
    timeout-minutes: 10
    # Permissions can be set per job, not per step.
    permissions:
      contents: read
      pull-requests: write
    steps:
      - uses: actions/checkout@v7.0.1
        with:
          # Full history, so the scan can see commits.
          fetch-depth: 0
      - uses: gitleaks/gitleaks-action@v3.0.0
        env:
          GITHUB_TOKEN: ${{ secrets.GITHUB_TOKEN }}
          # The action comments on the PR when it finds a leak, which needs
          # pull-requests: write. Without it the scan still fails the job, but
          # the comment silently fails too.
          GITLEAKS_ENABLE_COMMENTS: "true"
          # Only required for Organization accounts, not personal ones.
          GITLEAKS_LICENSE: ${{ secrets.GITLEAKS_LICENSE }}
```

Notes on the design:

- **The CI toolchain is pinned to `1.100.1`**, matching `rust-toolchain.toml`. Using
  `stable` there would run a different compiler than local builds, and rustfmt output
  genuinely differs between versions -- so `cargo fmt --check` could fail only in CI.

- **The `msrv` job builds with the `rust-version` toolchain** (1.95.0), separately from
  the pinned 1.100.1. Without it, nothing would catch a change that breaks the MSRV.
  It runs the lint gate too, not just the build: a newer compiler can suggest an
  API that does not exist in 1.95.0, which only the MSRV build would reject.
  (Verified: rustfmt 1.85.0 and 1.100.1 produce identical output on this repo,
  so the `fmt --check` step is safe on both.)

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

## 14. Document linting — typos and lychee

The docs *are* the specification here, so they deserve the same treatment as the
code. Two non-destructive checkers, both verified by running them against this
repo.

### 14.1 `typos-cli` — adopt now

[`typos-cli`](https://github.com/crate-ci/typos) 1.52.2 (crate-ci). Install with
`cargo install typos-cli --locked`.

**Verified result on this repo: exactly 4 findings, all the same false positive**
— `relm` inside `relm4` (a real GTK crate name) in `docs/GUI_PLAN.md` at lines
640, 683, 719, and 1670. **Zero** findings on `cpal`, `ringbuf`, `rubato`,
`realfft`, `SoapySDR`, `rtl-sdr`, `HackRF`, or `xrun`. Exit code is **2** when
findings exist, **0** when clean.

Note that typos is *correction-based* (~185k known typo→correction mappings), not
dictionary-based: a word it has never seen flagged as a typo is silently
accepted. That is why `crate`, `cpal`, and `xrun` pass, and why the only noise
here is an identifier that gets **split** into fragments.

The config schema has exactly three top-level keys (`files`, `default`, `type`).
**Top-level `[extend-words]` is rejected** — everything goes under `[default]`:

```toml
# typos.toml — repo root
# Docs: https://github.com/crate-ci/typos/blob/master/docs/reference.md

[default]
locale = "en"

# `relm4` is a Rust GUI crate name; typos splits it to "relm" and flags it.
# Docs: https://github.com/relm4/relm
extend-words = { relm = "relm" }

[files]
# Never spell-check vendored or generated trees.
extend-exclude = ["target/", "**/node_modules/"]
```

**Verified: this config takes the repo from 4 findings (exit 2) to 0 (exit 0).**

Command for CI — scope by passing paths, because **there is no `--type` filter**
(`--type-list` only *enumerates* the available types):

```bash
typos CLAUDE.md README.md docs/ src/ tests/ messages/ engine/ ui/ settings/ Cargo.toml deny.toml
```

`target/` is skipped automatically (typos respects `.gitignore`). **Do not** use
`--write-changes`/`-w` in CI — it rewrites files.

### 14.2 `lychee` — adopt now

[`lychee`](https://github.com/lycheeverse/lychee) 0.24.2. Install with
`cargo install lychee --locked`.

**Verified result on this repo: 439 links, 51 OK, 0 errors, exit 0** — run with
`--offline --no-progress --include-fragments`.

The decisive property: **lychee validates `#anchor` fragments, including
cross-file ones.** Verified directly — a synthetic file with one valid and one
invalid anchor produced "Cannot find fragment" and exit 2. This matters because
`docs/AUDIO_PLAN.md` links into `docs/ARCH_PLAN.md` headings, and markdownlint's
MD051 only validates fragments *within* the file being checked, so **lychee is
the only tool that covers those cross-file anchors.**

```bash
# Fast local gate (no network) — this is the one to put in the blocking lane:
lychee --offline --no-progress --include-fragments "CLAUDE.md" "README.md" "docs/*.md"

# Full check including external links (187 URLs) — run on a schedule, not every
# push; external checks are flaky (429s) and should not block a PR:
lychee --no-progress --cache --max-retries 3 "CLAUDE.md" "README.md" "docs/*.md"
```

`--offline` is how external checks are excluded — there is no
`--exclude-all-external`. There is also no `--include-path`; use `--exclude-path`
(regex on filesystem paths) and `--include` (regex on URLs).

```toml
# lychee.toml — repo root
# Docs: https://lychee.cli.rs/  Example: https://github.com/lycheeverse/lychee/blob/master/lychee.example.toml

no_progress = true

# Validate "#anchor" fragments in local Markdown (GitHub-style slugs).
include_fragments = "anchor-only"

# Accepted HTTP status codes (default: 100..=103, 200..=299).
accept = ["200..=299"]

# Retry each failing request up to 3 times before declaring it dead.
max_retries = 3

# Paths whose links are never checked.
exclude_path = [
    "^\\.github/",
    "^target/",
]
```

Exit codes: `0` = success, `1` = missing inputs/runtime failure, **2** = at least
one link failed, `3` = config error.

**Install gotcha:** `taiki-e/install-action` knows `typos` (with `typos-cli` as an
alias) but does **not** know `lychee` — it is absent from that action's `TOOLS.md`
(verified). lychee ships prebuilt binaries on its GitHub releases, so the workflow
installs it from the release tarball. The other names in this plan that the action
*does* support, verified against its `TOOLS.md`: `cargo-deny`, `cargo-nextest`,
`cargo-llvm-cov`, `cargo-hack`, `cargo-semver-checks`, `cargo-machete`,
`cargo-about`, `cargo-vet` — all Linux/macOS/Windows.

### 14.3 markdownlint — skip, with data

The default ruleset produces **2649 issues** on this repo, dominated by
MD013 (line length, 1989), MD060 (table-column-style, 340 — it fires on the
hand-aligned ASCII tables), and MD034 (bare URLs, 210). With a curated
`default: false` allowlist, exactly **one** real defect remains (a single stray
trailing space in `docs/ARCH_PLAN.md`).

That is a very expensive way to find one trailing space, and it duplicates
nothing that typos and lychee don't do better. **Skip** — this confirms the §2.3
decision rather than contradicting it. The `default: false` allowlist form
(`MD009`, `MD012`, `MD022`, `MD041`, `MD047`, `MD051`, `MD052`, `MD053`) is the
only viable configuration if you ever want it, and it must be check-only —
`--fix` would reformat the aligned tables.

### 14.4 `taplo` — skip

`taplo-cli` 0.10.0 was last released 2025-05-23 (~18 months). Its default
formatting (2-space indent, 80 columns, `align_comments = true`) conflicts with
Rust convention, and its config can only set options globally, not per-rule. With
one manifest and zero dependencies there is nothing to format. Revisit when the
workspace has multiple crates with real dependency lists.

### 14.5 Dependabot — adopt now

`cargo` and `github-actions` are both valid `package-ecosystem` values. Grouping
minor/patch updates into one PR is the standard practice and materially reduces
noise once the dependency set grows — with ten crates you'd otherwise get ten
PRs a week. It costs nothing today (zero dependencies) and starts mattering when
slint/cpal/rubato land.

```yaml
# .github/dependabot.yml
version: 2

updates:
  - package-ecosystem: "cargo"
    directory: "/"
    schedule:
      interval: "weekly"
      day: "monday"
    open-pull-requests-limit: 5
    # Keep the version requirement permissive; widen only when needed.
    versioning-strategy: "increase-if-necessary"
    groups:
      rust-minor-and-patch:
        applies-to: "version-updates"
        update-types:
          - "minor"
          - "patch"
        patterns:
          - "*"
    labels:
      - "dependencies"
      - "rust"

  - package-ecosystem: "github-actions"
    directory: "/"
    schedule:
      interval: "weekly"
      day: "monday"
    open-pull-requests-limit: 5
    groups:
      actions:
        applies-to: "version-updates"
        patterns:
          - "*"
    labels:
      - "dependencies"
      - "github-actions"
```

### 14.6 gitleaks — adopt later

gitleaks is a Go binary (not a crates.io crate); use
`gitleaks/gitleaks-action@v3.0.0` in CI. It needs **no** configuration for a Rust
repo — the built-in default rules apply, and the ruleset is language-agnostic, so
Rust is no more exposed than any other language. The realistic false positive is
the `generic-api-key` rule firing on a credential-shaped hex or Base64 literal in
a test fixture; suppress those with a `gitleaks:allow` comment on the line.

Add it when the CI workflow lands — there is nothing to leak in the repo today.

---

## 15. Reconciliation with `CLAUDE.md`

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

## 16. Tool version reference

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
| `dylint` | 6.4.0 | 2026-11-10 | Trail of Bits; custom lints. **MSRV 1.98** — not installable on 1.95 |
| `assert_no_alloc` | 1.1.2 | 2021-08-03 | forbids allocation on a thread — best fit for the hot-path rule |
| `allocation_counter` | 0.8.1 | 2023-09-21 | counts allocations; returns counts and bytes |
| `typos-cli` | 1.52.2 | 2026-11-11 | typo checking — 4 findings here, all `relm4` |
| `lychee` | 0.24.2 | 2026-05-01 | link + anchor checking — the only tool that covers cross-file anchors |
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

## 17. Sources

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
- Clippy lint list (1.100) — https://rust-lang.github.io/rust-clippy/rust-1.100.1/index.html
- crates.io API — https://crates.io/api/v1/crates/<name>
- dylint — https://github.com/trailofbits/dylint
- dylint_linting (the actual lint API) — https://docs.rs/dylint_linting/latest/dylint_linting/
- assert_no_alloc — https://docs.rs/assert_no_alloc/1.1.2/assert_no_alloc/
- allocation_counter — https://docs.rs/allocation_counter/latest/allocation_counter/
- Miri (Windows support, FFI limits) — https://github.com/rust-lang/miri
- rustc dev guide — sanitizers — https://rustc-dev-guide.rust-lang.org/sanitizers.html
- Rust unstable book — sanitizer flags — https://doc.rust-lang.org/beta/unstable-book/compiler-flags/sanitizer.html
- nextest — why process-per-test — https://nexte.st/docs/design/why-process-per-test/
- typos reference (config schema, CLI flags) — https://github.com/crate-ci/typos/blob/master/docs/reference.md
- typos design (correction-based, identifier splitting) — https://github.com/crate-ci/typos/blob/master/docs/design.md
- lychee README (flags, exit codes) — https://github.com/lycheeverse/lychee
- lychee anchors recipe (fragment validation) — https://lychee.cli.rs/recipes/anchors/
- editorconfig spec — https://editorconfig.org/
- gitattributes (`text`, `text=auto`, `eol`, `binary`) — https://git-scm.com/docs/gitattributes
- Dependabot config options — https://docs.github.com/en/code-security/dependabot/dependabot-version-updates/configuration-options-for-the-dependabot.yml-file
- gitleaks — https://github.com/gitleaks/gitleaks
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
