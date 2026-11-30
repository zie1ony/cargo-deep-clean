# cargo-target-cleaner

Finds every cargo `target` directory under a folder, shows how much disk each
one eats, lets you pick, and runs `cargo clean` on the ones you chose. With
digital rain.

```
╔═ CARGO TARGET CLEANER ═══════════════════════════════════════════════════════════╗
║ root /Users/you/workspace                                  39 targets · 42.3 GiB ║
╟──────────────────────────────────────────────────────────────────────────────────╢
║ ▸ [x]    8.3 GiB  ██████████  odra/cspr-name-contracts                   20d ago ║
║   [x]    7.0 GiB  █████████   odra/liquid-staking-contracts               2d ago ║
║   [ ]    5.0 GiB  ██████      odra/cargo-odra                            18d ago ║
╟───────────────────────────────────────────────────────────────────── 1–16 of 39 ─╢
║ selected 38/39  ▸  37.3 GiB to free                                              ║
║ ↑↓ move  space toggle  a all  n none  i invert                                   ║
║ enter red pill: clean selected   q blue pill: walk away                          ║
╚══════════════════════════════════════════════════════════════════════════════════╝
```

## Install

```sh
cargo install --path .
```

## Use

```sh
cargo target-cleaner              # scan the current directory, pick, clean
cargo target-cleaner ~/workspace  # scan somewhere else
cargo target-cleaner --dry-run    # just list what is there
cargo target-cleaner --yes        # clean everything found, no questions
cargo target-cleaner --no-rain    # same interface, no animation
```

`cargo-target-cleaner` works as a standalone command too.

| Key | Action |
| --- | --- |
| `↑` `↓` / `k` `j` | move |
| `PgUp` `PgDn` `Home` `End` / `g` `G` | jump |
| `space` | toggle the target under the cursor |
| `a` / `n` / `i` | select all / none / invert |
| `enter` | clean what is selected |
| `q` / `esc` / `ctrl-c` | leave without cleaning |

Everything starts selected; nothing is cleaned until you press `enter`. When
the output is piped, the tool only lists unless you pass `--yes`.

## What counts as a target

A directory is listed when it holds a `Cargo.toml` **and** a `target`
directory that cargo created (it carries `CACHEDIR.TAG`, `.rustc_info.json`,
or a `debug`/`release` folder). The scan skips hidden directories,
`node_modules`, symlinks, and anything inside a target directory.

Cleaning is always `cargo clean`, pinned to the exact directory that was
listed (`--manifest-path` + `--target-dir`), so an exported
`CARGO_TARGET_DIR` or a parent workspace cannot redirect it somewhere else.
Sizes count hard-linked artifacts once, so "freed" matches what you get back.

## Tests

```sh
cargo test
```

The end-to-end tests build mock crates in a temp directory and run the real
binary against the real `cargo clean`, including the interactive picker
through a pseudo-terminal.
