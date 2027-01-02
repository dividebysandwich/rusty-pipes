# Web UI

The web interface of Rusty Pipes, written in Rust with [Leptos](https://leptos.dev) and compiled to WebAssembly. It talks to the REST API and the WebSocket of the program, like any other client.

You only need the tools below to change this page. The built page is committed in `assets/web` and becomes part of the program, so `cargo build` works without them.

## Tools

```sh
rustup target add wasm32-unknown-unknown
cargo install trunk
```

[Trunk](https://trunkrs.dev) fetches the matching `wasm-bindgen` and [Tailwind CSS](https://tailwindcss.com) by itself; Node is not needed. With `wasm-opt` (from binaryen) installed the page gets smaller.

## Commands

Run them in this folder.

```sh
trunk serve                 # http://localhost:3000/ui/, rebuilt on every change, using the rusty-pipes on port 8080
cargo test                  # the tests of the logic, on your own machine
./build.sh                  # writes ../assets/web; commit it together with your change
```

`trunk serve` leaves `assets/web` alone. To use a Rusty Pipes on another address, change the port or host of the `[[proxy]]` entries in `Trunk.toml`.

## Where things are

The parts of the page are sorted by size. Each level only uses its own and those above it in this table, which a test checks.

| Folder | What it holds |
| --- | --- |
| `src/shared` | Everything that isn't a part of the page, see below |
| `src/atoms` | The smallest parts: buttons, tiles with tap and long press, sliders, lists, the frame of a dialog |
| `src/molecules` | Small groups of them, e.g. a selection list behind an icon |
| `src/organisms` | What does something for the organ: the sections of the tabs, the console, the dialogs |
| `src/templates` | The frame of a page with its bar and tabs |
| `src/pages` | The page of a loaded organ, and the one shown before |

| File in `src/shared` | What it holds |
| --- | --- |
| `api.rs` | The answers of the REST API, and the requests |
| `store.rs` | Everything the page shows, as signals; texts, toasts and dialogs |
| `connection.rs` | The WebSocket, and fetching what it reports as changed |
| `settings.rs` | Reading and changing a setting before an organ is loaded |
| `theme.rs` | The light and the dark theme |
| `panel_logic.rs`, `format.rs` | Logic without a browser, with tests |

The look of a part is written next to its markup, with the classes of Tailwind CSS. Only the colors of both themes, the animations and a few rules for the whole page are in `style.css`. Tailwind finds classes by reading the source, so always write them out in full: `"bg-primary"` works, `format!("bg-{color}")` doesn't.

The icons are those of [Lucide](https://lucide.dev/icons), from the crate `lucide-leptos`. It has a feature for each category of icons; an icon that isn't found may need another one in `Cargo.toml`.

All texts come from `locales/*.yaml` through `src/i18n_web.rs` of the program. The page is built again when the language changes, so `t("key")` can be used like a plain string.
