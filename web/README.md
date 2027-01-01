# Web UI

The web interface of Rusty Pipes: React, Tailwind and [shadcn](https://ui.shadcn.com) components, built with [Bun](https://bun.sh) 1.5 or newer.

You only need Bun to change this page. The finished page is committed as `assets/web/index.html` and becomes part of the program, so `cargo build` works without it.

```sh
bun install
bun run dev      # http://localhost:3000/ui/ with hot reload, using the rusty-pipes that runs on port 8080
bun run verify   # format, types, lint and tests
bun run build    # writes ../assets/web/index.html, commit it together with your change
```

`RUSTY_PIPES=http://organ.local:8080 bun run dev` uses a rusty-pipes on another address, `PORT` changes the port of the page.

The components are grouped by atomic design. Each level only uses its own level and those below it: `atoms`, `molecules`, `organisms`, `templates`, `pages`. The files with lower case names in `atoms` come from shadcn. All texts come from `locales/*.yaml` through `src/i18n_web.rs`.
