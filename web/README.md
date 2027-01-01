# Web UI

The web interface of Rusty Pipes, written in Rust with [Leptos](https://leptos.dev) and compiled to WebAssembly. It talks to the REST API and the WebSocket of the program, like any other client.

You only need the tools below to change this page. The built page is committed in `assets/web` and becomes part of the program, so `cargo build` works without them.

## Tools

```sh
rustup target add wasm32-unknown-unknown
cargo install trunk
```

[Trunk](https://trunkrs.dev) fetches the matching `wasm-bindgen` by itself. With `wasm-opt` (from binaryen) installed the page gets smaller.

## Commands

Run them in this folder.

```sh
trunk serve                 # http://localhost:3000/ui/, rebuilt on every change, using the rusty-pipes on port 8080
cargo test                  # the tests of the logic, on your own machine
./build.sh                  # writes ../assets/web; commit it together with your change
```

`trunk serve` leaves `assets/web` alone. To use a Rusty Pipes on another address, change the port or host of the `[[proxy]]` entries in `Trunk.toml`.

## Where things are

| File | What it holds |
| --- | --- |
| `src/api.rs` | The answers of the REST API, and the requests |
| `src/store.rs` | Everything the page shows, as signals; texts, toasts and dialogs |
| `src/theme.rs` | The light and the dark theme |
| `src/connection.rs` | The WebSocket, and fetching what it reports as changed |
| `src/ui.rs` | Building blocks: tiles with tap and long press, sliders, dialogs, the frame of a page |
| `src/play.rs` | The tabs of a loaded organ |
| `src/console.rs`, `src/panel.rs` | Organ mode: as lists of controls, and as the organ draws its console |
| `src/panel_logic.rs`, `src/format.rs` | Logic without a browser, with tests |
| `src/config.rs` | The page shown before an organ is loaded |
| `src/dialogs.rs` | What opens above the page |
| `style.css` | All styles |

All texts come from `locales/*.yaml` through `src/i18n_web.rs` of the program. The page is built again when the language changes, so `t("key")` can be used like a plain string.
