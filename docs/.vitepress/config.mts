import { defineConfig } from "vitepress";

const hostname = process.env.DOCS_HOSTNAME;

export default defineConfig({
  lang: "en-US",
  base: process.env.DOCS_BASE || "/",
  title: "dozy",
  description: "Safely watch, review, and apply Docker Compose image updates",
  ...(hostname ? { sitemap: { hostname } } : {}),
  cleanUrls: true,
  // Maintainer notes and history that live under docs/ but are not site pages.
  srcExclude: ["releasing.md", "specs/**", "screenshots/**"],
  appearance: false,
  themeConfig: {
    logo: { src: "/icon.svg", alt: "dozy" },
    nav: [
      { text: "Guide", link: "/getting-started" },
      { text: "Configuration", link: "/configuration" },
      { text: "Self-update", link: "/self-update" },
    ],
    sidebar: [
      {
        text: "Guide",
        items: [
          { text: "Getting started", link: "/getting-started" },
          { text: "Configuration", link: "/configuration" },
          { text: "Self-update", link: "/self-update" },
        ],
      },
    ],
    socialLinks: [{ icon: "github", link: "https://github.com/samuelloranger/dozy" }],
    outline: [2, 3],
  },
});
