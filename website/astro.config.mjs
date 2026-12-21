import { defineConfig } from "astro/config";

const path = process.env.BASE_PATH?.replace(/^\/+|\/+$/g, "");

export default defineConfig({
  output: "static",
  base: path ? `/${path}/` : "/",
  trailingSlash: "always",
});
