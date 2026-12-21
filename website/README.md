# Furami website

Static Astro site for [furami.antho.dev](https://furami.antho.dev). Requires Node 24.

```sh
npm ci
npm test
npm run dev
npm run build
npm run preview
```

Production builds use the root base (`/`), as the site is served from a custom domain. Set `BASE_PATH` only for a subpath preview, for example `BASE_PATH=preview npm run build`.
