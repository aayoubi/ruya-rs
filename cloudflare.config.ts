// cf project config for the Ruya website: an assets-only Worker serving site/.
// Deploy with `make site-deploy` (copies docs/images into site/img, then `cf deploy site`).
// Plain object instead of defineConfig() from "cf/config" so no npm install is needed.
export default {
  worker: {
    name: "ruya",
    compatibilityDate: "2026-12-29",
    domains: ["ruya.aayo.dev"],
    workersDev: true,
    assets: {
      // site/404.html, with a 404 status, for any unknown path. It uses root-absolute links.
      notFoundHandling: "404-page",
    },
  },
};
